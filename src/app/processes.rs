use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use regex_lite::{Regex, RegexBuilder};
use serde::Deserialize;

use crate::model::{Group, Process, ProcessId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortKey {
    #[default]
    Cpu,
    Memory,
    Time,
    Pid,
    Name,
    User,
    Nice,
    Io,
    Gpu,
    Command,
}

impl SortKey {
    pub const ALL: [Self; 10] = [
        Self::Cpu,
        Self::Memory,
        Self::Time,
        Self::Pid,
        Self::Name,
        Self::User,
        Self::Nice,
        Self::Io,
        Self::Gpu,
        Self::Command,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "mem",
            Self::Time => "time",
            Self::Pid => "pid",
            Self::Name => "name",
            Self::User => "user",
            Self::Nice => "nice",
            Self::Io => "io",
            Self::Gpu => "gpu",
            Self::Command => "command",
        }
    }

    /// The name in the config file.
    pub fn name(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            _ => self.label(),
        }
    }

    /// Large numbers are interesting, names are read from A to Z.
    pub fn is_descending(self) -> bool {
        matches!(
            self,
            Self::Cpu | Self::Memory | Self::Time | Self::Io | Self::Gpu
        )
    }

    /// Like `compare` for the sums. PID and nice value make no sense here, so the number
    /// of processes and the name are used.
    fn compare_groups(self, a: &GroupRow, b: &GroupRow) -> Ordering {
        match self {
            Self::Cpu => compare_numbers(a.cpu, b.cpu),
            Self::Memory => a.memory.cmp(&b.memory),
            Self::Time => a.cpu_time.total_cmp(&b.cpu_time),
            Self::Pid => a.count.cmp(&b.count),
            Self::User => a.group.kind.label().cmp(b.group.kind.label()),
            Self::Io => compare_numbers(a.io, b.io),
            Self::Gpu => compare_numbers(a.gpu, b.gpu),
            Self::Name | Self::Nice => a.group.name.cmp(&b.group.name),
            Self::Command => a.first.cmp(&b.first),
        }
    }

    fn compare(self, a: &Process, b: &Process) -> Ordering {
        let text = |a: &str, b: &str| {
            let lower = |text: &str| text.to_lowercase();
            lower(a).cmp(&lower(b))
        };
        match self {
            Self::Cpu => compare_numbers(a.cpu, b.cpu),
            Self::Memory => a.memory.cmp(&b.memory),
            Self::Time => a.cpu_time.total_cmp(&b.cpu_time),
            Self::Pid => a.id.cmp(&b.id),
            Self::Name => text(&a.name, &b.name),
            Self::User => a.user.cmp(&b.user),
            Self::Nice => a.nice.cmp(&b.nice),
            Self::Io => compare_numbers(a.io, b.io),
            Self::Gpu => compare_numbers(a.gpu, b.gpu),
            Self::Command => text(&a.command, &b.command),
        }
    }
}

/// Missing values come after a real 0.
fn compare_numbers(a: Option<f64>, b: Option<f64>) -> Ordering {
    a.unwrap_or(-1.0).total_cmp(&b.unwrap_or(-1.0))
}

/// A line of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Process {
        /// Position in the process list of the snapshot.
        index: usize,
        id: ProcessId,
        /// Lines of the tree, empty in the flat list.
        prefix: String,
    },
    Group(GroupRow),
}

/// The sums of a group. Memory that processes share is counted several times.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupRow {
    pub group: Arc<Group>,
    pub open: bool,
    pub count: usize,
    pub cpu: Option<f64>,
    pub cpu_time: f64,
    pub memory: u64,
    pub io: Option<f64>,
    pub gpu: Option<f64>,
    /// Name of the oldest process.
    pub first: Arc<str>,
}

/// Finds a line again after the list has changed.
#[derive(Clone, Debug, PartialEq)]
enum RowKey {
    Process(ProcessId),
    Group(Arc<Group>),
}

impl Row {
    fn key(&self) -> RowKey {
        match self {
            Self::Process { id, .. } => RowKey::Process(*id),
            Self::Group(row) => RowKey::Group(Arc::clone(&row.group)),
        }
    }
}

/// The sums of all groups, sorted by name.
pub fn group_totals(processes: &[Process]) -> Vec<GroupRow> {
    let view = ProcessView {
        groups: true,
        sort: SortKey::Name,
        ..ProcessView::default()
    };
    let order: Vec<usize> = (0..processes.len()).collect();
    let rows = view.group_rows(processes, &order).into_iter();
    rows.filter_map(|row| match row {
        Row::Group(row) => Some(row),
        Row::Process { .. } => None,
    })
    .collect()
}

impl GroupRow {
    fn new(processes: &[Process], members: &[usize], open: bool) -> Option<Self> {
        let all = || members.iter().map(|&index| &processes[index]);
        let first = all().min_by_key(|process| process.id.start_time)?;
        // Unknown only if it is unknown for every member.
        let sum = |value: fn(&Process) -> Option<f64>| all().filter_map(value).reduce(|a, b| a + b);
        Some(Self {
            group: Arc::clone(&first.group),
            open,
            count: members.len(),
            cpu: sum(|process| process.cpu),
            cpu_time: all().map(|process| process.cpu_time).sum(),
            memory: all().map(|process| process.memory).sum(),
            io: sum(|process| process.io),
            gpu: sum(|process| process.gpu),
            first: Arc::clone(&first.name),
        })
    }
}

#[derive(Debug, Default)]
enum Filter {
    #[default]
    None,
    /// Lower case.
    Text(String),
    Regex(Regex),
    /// Shows everything until the expression is complete.
    Invalid,
}

impl Filter {
    fn new(text: &str) -> Self {
        match text.strip_prefix('!') {
            None if text.is_empty() => Self::None,
            None => Self::Text(text.to_lowercase()),
            Some("") => Self::None,
            Some(pattern) => RegexBuilder::new(pattern)
                .case_insensitive(true)
                .build()
                .map_or(Self::Invalid, Self::Regex),
        }
    }

    fn matches(&self, process: &Process) -> bool {
        match self {
            Self::None | Self::Invalid => true,
            Self::Text(text) => {
                process.name.to_lowercase().contains(text)
                    || process.command.to_lowercase().contains(text)
                    || process.user.to_lowercase().contains(text)
                    || process.group.name.to_lowercase().contains(text)
                    || process.id.pid.to_string() == *text
            }
            Self::Regex(regex) => {
                regex.is_match(&process.name)
                    || regex.is_match(&process.command)
                    || regex.is_match(&process.user)
                    || regex.is_match(&process.group.name)
            }
        }
    }
}

/// A process that stays in the middle of the list, wherever it is sorted.
#[derive(Clone, Debug, PartialEq)]
pub struct Followed {
    pub id: ProcessId,
    pub name: Arc<str>,
    pub ended: bool,
}

/// How the process list is shown.
#[derive(Debug, Default)]
pub struct ProcessView {
    pub sort: SortKey,
    pub reverse: bool,
    pub tree: bool,
    /// Sums per service, app, container and so on. Wins over `tree`.
    pub groups: bool,
    filter: Filter,
    filter_text: String,
    /// Text to return to if editing is cancelled.
    before_edit: Option<String>,
    collapsed: HashSet<ProcessId>,
    open_groups: HashSet<Arc<Group>>,
    selected: Option<RowKey>,
    followed: Option<Followed>,
    offset: usize,
    height: usize,
    rows: Vec<Row>,
}

impl ProcessView {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn visible_rows(&self) -> &[Row] {
        let start = self.offset.min(self.rows.len());
        let end = (start + self.height).min(self.rows.len());
        &self.rows[start..end]
    }

    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn is_selected(&self, row: &Row) -> bool {
        self.selected.as_ref() == Some(&row.key())
    }

    pub fn selected<'a>(&self, processes: &'a [Process]) -> Option<&'a Process> {
        let Row::Process { index, id, .. } = self.rows.get(self.selected_row()?)? else {
            return None;
        };
        processes.get(*index).filter(|process| process.id == *id)
    }

    /// Opens or closes the selected group. False if none is selected.
    pub fn toggle_group(&mut self) -> bool {
        let Some(RowKey::Group(group)) = &self.selected else {
            return false;
        };
        if !self.open_groups.remove(group) {
            self.open_groups.insert(Arc::clone(group));
        }
        true
    }

    pub fn group_is_selected(&self) -> bool {
        matches!(self.selected, Some(RowKey::Group(_)))
    }

    pub fn followed(&self) -> Option<&Followed> {
        self.followed.as_ref()
    }

    /// Follows the given process, or stops if it is already followed.
    pub fn toggle_follow(&mut self, id: ProcessId, name: &Arc<str>) {
        if self.followed.take().is_some_and(|old| old.id == id) {
            return;
        }
        self.selected = Some(RowKey::Process(id));
        self.followed = Some(Followed {
            id,
            name: Arc::clone(name),
            ended: false,
        });
        self.show_selection();
    }

    fn selected_row(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| row.key() == *selected)
    }

    /// Number of rows that fit. Known only when the layout is.
    pub fn set_height(&mut self, height: usize) {
        if self.height != height {
            self.height = height;
            self.show_selection();
        }
    }

    pub fn page(&self) -> isize {
        isize::try_from(self.height.max(1)).unwrap_or(1)
    }

    pub fn move_by(&mut self, by: isize) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let row = match self.selected_row() {
            Some(row) => row.saturating_add_signed(by).min(last),
            // The first key press selects what is already visible.
            None if by == isize::MIN => 0,
            None if by == isize::MAX => last,
            None => self.offset.min(last),
        };
        self.selected = Some(self.rows[row].key());
        self.followed = None;
        self.show_selection();
    }

    pub fn select_row(&mut self, row: usize) {
        if let Some(row) = self.visible_rows().get(row) {
            self.selected = Some(row.key());
            self.followed = None;
        }
    }

    /// Scrolls without a selection, which would otherwise hold the view.
    pub fn scroll(&mut self, by: isize) {
        self.selected = None;
        self.followed = None;
        self.offset = self.offset.saturating_add_signed(by);
        self.limit_offset();
    }

    fn limit_offset(&mut self) {
        self.offset = self.offset.min(self.rows.len().saturating_sub(self.height));
    }

    fn show_selection(&mut self) {
        if let Some(row) = self.selected_row() {
            let first = (row + 1).saturating_sub(self.height);
            self.offset = if self.followed.is_some() {
                row.saturating_sub(self.height / 2)
            } else {
                self.offset.clamp(first.min(row), row)
            };
        }
        self.limit_offset();
    }

    pub fn sort_by(&mut self, key: SortKey) {
        self.reverse = self.sort == key && !self.reverse;
        self.sort = key;
    }

    pub fn sort_step(&mut self, by: isize) {
        let count = SortKey::ALL.len();
        let now = SortKey::ALL.iter().position(|key| *key == self.sort);
        let next = (now.unwrap_or(0) + count).saturating_add_signed(by) % count;
        self.sort = SortKey::ALL[next];
        self.reverse = false;
    }

    pub fn is_descending(&self) -> bool {
        self.sort.is_descending() != self.reverse
    }

    pub fn set_collapsed(&mut self, collapsed: bool) {
        match &self.selected {
            Some(RowKey::Group(group)) if collapsed => {
                self.open_groups.remove(group);
            }
            Some(RowKey::Group(group)) => {
                self.open_groups.insert(Arc::clone(group));
            }
            Some(RowKey::Process(id)) if self.tree && !self.groups => {
                if collapsed {
                    self.collapsed.insert(*id);
                } else {
                    self.collapsed.remove(id);
                }
            }
            _ => {}
        }
    }

    pub fn filter_text(&self) -> &str {
        &self.filter_text
    }

    pub fn filter_is_invalid(&self) -> bool {
        matches!(self.filter, Filter::Invalid)
    }

    pub fn is_editing(&self) -> bool {
        self.before_edit.is_some()
    }

    pub fn edit_filter(&mut self) {
        self.before_edit = Some(self.filter_text.clone());
    }

    pub fn type_filter(&mut self, c: char) {
        self.filter_text.push(c);
        self.filter = Filter::new(&self.filter_text);
    }

    pub fn delete_filter_char(&mut self) {
        self.filter_text.pop();
        self.filter = Filter::new(&self.filter_text);
    }

    pub fn accept_filter(&mut self) {
        self.before_edit = None;
    }

    /// Leaves the filter line, or else drops the selection.
    pub fn cancel(&mut self) {
        match self.before_edit.take() {
            Some(text) => {
                self.filter = Filter::new(&text);
                self.filter_text = text;
            }
            None => {
                self.selected = None;
                self.followed = None;
            }
        }
    }

    pub fn clear_filter(&mut self) {
        self.before_edit = None;
        self.filter_text.clear();
        self.filter = Filter::None;
    }

    /// Calculates the rows again after new data or a changed setting.
    /// `complete` is false for a shortened list, in which a missing process may be alive.
    pub fn rebuild(&mut self, processes: &[Process], complete: bool) {
        let mut order: Vec<usize> = (0..processes.len()).collect();
        let descending = self.is_descending();
        order.sort_by(|&a, &b| {
            let (a, b) = (&processes[a], &processes[b]);
            let result = self.sort.compare(a, b);
            let result = if descending { result.reverse() } else { result };
            result.then_with(|| a.id.cmp(&b.id))
        });
        self.rows = if self.groups {
            self.group_rows(processes, &order)
        } else if self.tree {
            self.tree_rows(processes, &order)
        } else {
            let matching = order
                .iter()
                .filter(|&&i| self.filter.matches(&processes[i]));
            let row = |&index: &usize| Row::Process {
                index,
                id: processes[index].id,
                prefix: String::new(),
            };
            matching.map(row).collect()
        };
        if complete && !processes.is_empty() {
            let alive: HashSet<ProcessId> = processes.iter().map(|p| p.id).collect();
            self.collapsed.retain(|id| alive.contains(id));
            // A group without processes disappears, but can come back.
            self.selected.take_if(|key| match key {
                RowKey::Process(id) => !alive.contains(id),
                RowKey::Group(_) => false,
            });
            if let Some(followed) = &mut self.followed {
                followed.ended = !alive.contains(&followed.id);
            }
        }
        self.show_selection();
    }

    fn group_rows(&self, processes: &[Process], order: &[usize]) -> Vec<Row> {
        let mut members: HashMap<&Arc<Group>, Vec<usize>> = HashMap::new();
        for &index in order {
            let process = &processes[index];
            if self.filter.matches(process) {
                members.entry(&process.group).or_default().push(index);
            }
        }
        let mut groups: Vec<(GroupRow, Vec<usize>)> = members
            .into_iter()
            .filter_map(|(group, members)| {
                let open = self.open_groups.contains(group);
                Some((GroupRow::new(processes, &members, open)?, members))
            })
            .collect();
        let descending = self.is_descending();
        groups.sort_by(|(a, _), (b, _)| {
            let result = self.sort.compare_groups(a, b);
            let result = if descending { result.reverse() } else { result };
            result
                .then_with(|| a.group.name.cmp(&b.group.name))
                .then_with(|| a.group.kind.label().cmp(b.group.kind.label()))
        });
        let mut rows = Vec::new();
        for (row, members) in groups {
            let open = row.open;
            rows.push(Row::Group(row));
            let members = members.into_iter().filter(|_| open);
            rows.extend(members.map(|index| Row::Process {
                index,
                id: processes[index].id,
                prefix: "    ".into(),
            }));
        }
        rows
    }

    fn tree_rows(&self, processes: &[Process], order: &[usize]) -> Vec<Row> {
        let by_pid: HashMap<i32, usize> = processes
            .iter()
            .enumerate()
            .map(|(index, process)| (process.id.pid, index))
            .collect();
        let parent = |index: usize| {
            let parent = *by_pid.get(&processes[index].parent)?;
            (parent != index).then_some(parent)
        };
        // A match also needs its ancestors, or the tree would fall apart.
        let mut shown = vec![false; processes.len()];
        for &index in order {
            if self.filter.matches(&processes[index]) {
                let mut next = Some(index);
                while let Some(index) = next.filter(|&index| !shown[index]) {
                    shown[index] = true;
                    next = parent(index);
                }
            }
        }
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut roots = Vec::new();
        for &index in order.iter().filter(|&&index| shown[index]) {
            match parent(index) {
                Some(parent) => children.entry(parent).or_default().push(index),
                None => roots.push(index),
            }
        }
        // Without recursion, because the depth is not under our control.
        let mut rows = Vec::with_capacity(order.len());
        let mut stack: Vec<(usize, String, String)> = Vec::new();
        for &root in roots.iter().rev() {
            stack.push((root, String::new(), String::new()));
        }
        while let Some((index, own, inherited)) = stack.pop() {
            let id = processes[index].id;
            let below = children.get(&index).map_or(&[][..], Vec::as_slice);
            let collapsed = self.collapsed.contains(&id) && !below.is_empty();
            let mark = if collapsed { "[+] " } else { "" };
            rows.push(Row::Process {
                index,
                id,
                prefix: format!("{own}{mark}"),
            });
            if collapsed {
                continue;
            }
            for (position, &child) in below.iter().enumerate().rev() {
                let last = position + 1 == below.len();
                let (branch, space) = if last {
                    ("└─ ", "   ")
                } else {
                    ("├─ ", "│  ")
                };
                stack.push((
                    child,
                    format!("{inherited}{branch}"),
                    format!("{inherited}{space}"),
                ));
            }
        }
        rows
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn process(pid: i32, parent: i32, name: &str, cpu: f64) -> Process {
        Process {
            id: ProcessId { pid, start_time: 1 },
            parent,
            name: name.into(),
            command: format!("/usr/bin/{name} --run").into(),
            group: Arc::new(Group {
                kind: crate::model::GroupKind::Service,
                name: name.into(),
            }),
            user: "user".into(),
            state: 'S',
            nice: 0,
            cpu: Some(cpu),
            cpu_time: 1.0,
            age: None,
            memory: 1000 + pid as u64,
            io: None,
            gpu: None,
        }
    }

    fn sample() -> Vec<Process> {
        vec![
            process(1, 0, "init", 0.0),
            process(20, 1, "Shell", 1.0),
            process(30, 20, "make", 5.0),
            process(31, 20, "cc", 80.0),
            process(40, 1, "web", 3.0),
        ]
    }

    fn view(height: usize) -> ProcessView {
        let mut view = ProcessView::default();
        view.set_height(height);
        view.rebuild(&sample(), true);
        view
    }

    fn pids(view: &ProcessView) -> Vec<i32> {
        view.rows().iter().map(pid).collect()
    }

    fn pid(row: &Row) -> i32 {
        match row {
            Row::Process { id, .. } => id.pid,
            Row::Group(_) => 0,
        }
    }

    fn prefix(row: &Row) -> &str {
        match row {
            Row::Process { prefix, .. } => prefix,
            Row::Group(row) => &row.group.name,
        }
    }

    #[test]
    fn groups_have_sums_and_open() {
        let mut processes = vec![
            process(1, 0, "init", 1.0),
            process(20, 1, "web", 4.0),
            process(21, 20, "web", 5.0),
        ];
        processes[1].io = Some(10.0);
        let mut view = ProcessView {
            groups: true,
            ..ProcessView::default()
        };
        view.set_height(10);
        view.rebuild(&processes, true);
        let Row::Group(web) = &view.rows()[0] else {
            panic!("no group");
        };
        assert_eq!((&*web.group.name, web.count), ("web", 2));
        assert_eq!((web.cpu, web.io, web.gpu), (Some(9.0), Some(10.0), None));
        view.move_by(1);
        view.set_collapsed(false);
        view.rebuild(&processes, true);
        let pids: Vec<_> = view.rows().iter().map(pid).collect();
        assert_eq!(pids, [0, 21, 20, 0]);
        // The selection stays with the group, wherever it moves.
        processes[0].cpu = Some(99.0);
        view.rebuild(&processes, true);
        assert!(view.group_is_selected() && view.is_selected(&view.rows()[1]));
    }

    #[test]
    fn sorting() {
        let mut view = view(10);
        assert_eq!(pids(&view), [31, 30, 40, 20, 1]);
        view.sort_by(SortKey::Cpu);
        view.rebuild(&sample(), true);
        assert_eq!(
            pids(&view),
            [1, 20, 40, 30, 31],
            "same column again reverses"
        );
        view.sort_by(SortKey::Name);
        view.rebuild(&sample(), true);
        assert_eq!(
            pids(&view),
            [31, 1, 30, 20, 40],
            "upper case does not matter"
        );
        view.sort_step(-1);
        assert_eq!(view.sort, SortKey::Pid);
    }

    #[test]
    fn selection_follows_the_process() {
        let mut view = view(2);
        view.move_by(1);
        view.move_by(1);
        assert_eq!(view.selected(&sample()).unwrap().id.pid, 30);
        let mut processes = sample();
        processes[2].cpu = Some(0.0);
        view.rebuild(&processes, true);
        assert_eq!(view.selected(&processes).unwrap().id.pid, 30);
        assert!(view.visible_rows().iter().any(|row| view.is_selected(row)));
    }

    #[test]
    fn reused_pid_is_not_selected() {
        let mut view = view(5);
        view.move_by(1);
        let mut processes = sample();
        processes[3].id.start_time = 99;
        view.rebuild(&processes, true);
        assert_eq!(view.selected(&processes), None);
    }

    #[test]
    fn filter_by_text_and_regex() {
        let mut view = view(10);
        let mut set = |text: &str| {
            view.clear_filter();
            text.chars().for_each(|c| view.type_filter(c));
            view.rebuild(&sample(), true);
            (pids(&view), view.filter_is_invalid())
        };
        assert_eq!(set("SHELL"), (vec![20], false));
        assert_eq!(set("40"), (vec![40], false));
        assert_eq!(set("!^(cc|make)$"), (vec![31, 30], false));
        assert!(set("!(").1);
        assert_eq!(set("!(").0.len(), 5);
    }

    #[test]
    fn cancelled_filter_returns_to_the_old_one() {
        let mut view = view(10);
        view.edit_filter();
        view.type_filter('w');
        view.accept_filter();
        view.edit_filter();
        view.type_filter('x');
        view.cancel();
        assert_eq!(view.filter_text(), "w");
        assert!(!view.is_editing());
    }

    #[test]
    fn tree_with_collapsed_branch() {
        let mut view = view(10);
        view.tree = true;
        view.rebuild(&sample(), true);
        let lines = |view: &ProcessView| -> Vec<String> {
            let row = |row: &Row| format!("{}{}", prefix(row), pid(row));
            view.rows().iter().map(row).collect()
        };
        assert_eq!(
            lines(&view),
            ["1", "├─ 40", "└─ 20", "   ├─ 31", "   └─ 30"]
        );
        view.move_by(isize::MIN);
        view.move_by(2);
        view.set_collapsed(true);
        view.rebuild(&sample(), true);
        assert_eq!(lines(&view), ["1", "├─ 40", "└─ [+] 20"]);
    }

    #[test]
    fn filtered_tree_keeps_ancestors() {
        let mut view = view(10);
        view.tree = true;
        view.type_filter('c');
        view.type_filter('c');
        view.rebuild(&sample(), true);
        assert_eq!(pids(&view), [1, 20, 31]);
    }

    #[test]
    fn empty_list() {
        let mut view = view(3);
        view.rebuild(&[], true);
        view.move_by(1);
        view.scroll(5);
        view.select_row(0);
        assert!(view.visible_rows().is_empty());
        view.set_height(0);
        assert!(view.visible_rows().is_empty());
    }
}
