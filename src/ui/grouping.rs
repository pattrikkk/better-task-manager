//! Processes page rows: Apps / Background / Windows sections, with helper
//! processes grouped under the app that started them (like Windows Task Manager).

use std::collections::{HashMap, HashSet};

use crate::engine::model::ProcessRow;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Apps,
    Background,
    Windows,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Section::Apps => "Apps",
            Section::Background => "Background processes",
            Section::Windows => "Windows processes",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Section::Apps => "apps",
            Section::Background => "background",
            Section::Windows => "windows",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Group {
    pub key: String,
    pub section: Section,
    pub label: String,
    pub procs: Vec<ProcessRow>,
    pub cpu: f32,
    pub memory: u64,
    pub disk_per_sec: u64,
    pub gpu: Option<f32>,
    pub exe: Option<String>,
    pub protected: bool,
}

#[derive(Clone, Debug)]
pub enum Row {
    Heading { section: Section, count: usize },
    Group(Group),
    Child { key: String, p: ProcessRow },
}

impl Row {
    pub fn key(&self) -> String {
        match self {
            Row::Heading { section, .. } => format!("h:{}", section.id()),
            Row::Group(g) => g.key.clone(),
            Row::Child { key, .. } => key.clone(),
        }
    }
    pub fn procs(&self) -> Vec<ProcessRow> {
        match self {
            Row::Heading { .. } => vec![],
            Row::Group(g) => g.procs.clone(),
            Row::Child { p, .. } => vec![p.clone()],
        }
    }
    pub fn label(&self) -> String {
        match self {
            Row::Heading { section, .. } => section.label().into(),
            Row::Group(g) => g.label.clone(),
            Row::Child { p, .. } => p.name.clone(),
        }
    }
}

pub fn proc_key(p: &ProcessRow) -> String {
    format!("p:{}-{}", p.pid, p.start_time)
}

/// Parents whose children are separate programs, not parts of one app.
const TREE_BARRIERS: [&str; 13] = [
    "explorer.exe", "svchost.exe", "services.exe", "wininit.exe", "winlogon.exe", "userinit.exe",
    "sihost.exe", "runtimebroker.exe", "dllhost.exe", "taskhostw.exe", "system", "smss.exe", "csrss.exe",
];

/// A process without a window of its own belongs to the nearest ancestor that
/// is an app. Returns pid -> that ancestor's lowercase exe name.
fn app_roots(procs: &[ProcessRow], apps: &HashSet<String>) -> HashMap<u32, String> {
    let by_pid: HashMap<u32, &ProcessRow> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut roots = HashMap::new();
    for p in procs {
        if apps.contains(&p.name.to_lowercase()) {
            continue; // an app is its own group
        }
        let mut cur = p;
        for _ in 0..16 {
            let Some(ppid) = cur.parent_pid else { break };
            let Some(parent) = by_pid.get(&ppid) else { break };
            // A parent that started after its "child" is a recycled PID.
            if parent.start_time > cur.start_time {
                break;
            }
            let name = parent.name.to_lowercase();
            if TREE_BARRIERS.contains(&name.as_str()) {
                break;
            }
            if apps.contains(&name) {
                roots.insert(p.pid, name);
                break;
            }
            cur = parent;
        }
    }
    roots
}

fn section_of(p: &ProcessRow, apps: &HashSet<String>) -> Section {
    if apps.contains(&p.name.to_lowercase()) {
        return Section::Apps;
    }
    let exe = p.exe.as_deref().unwrap_or("").to_lowercase();
    if p.protected || p.session == Some(0) || exe.starts_with("c:\\windows\\") || (p.exe.is_none() && p.user.is_none()) {
        return Section::Windows;
    }
    Section::Background
}

pub struct Options<'a> {
    pub query: &'a str,
    pub grouped: bool,
    pub sort_key: &'a str,
    pub sort_desc: bool,
    pub expanded: &'a HashSet<String>,
    /// When set, groups keep this order (pointer is over the list).
    pub frozen: Option<&'a HashMap<String, usize>>,
}

/// Returns the rows to show and the group order (for freezing later).
pub fn build(all: &[ProcessRow], o: &Options) -> (Vec<Row>, HashMap<String, usize>) {
    let q = o.query.trim().to_lowercase();
    let matches = |p: &ProcessRow| {
        q.is_empty()
            || p.name.to_lowercase().contains(&q)
            || p.pid.to_string().starts_with(&q)
            || p.window_title.as_deref().is_some_and(|t| t.to_lowercase().contains(&q))
    };
    let apps: HashSet<String> = all.iter().filter(|p| p.window_title.is_some()).map(|p| p.name.to_lowercase()).collect();
    // explorer.exe has windows too, but never collects other programs.
    let parent_apps: HashSet<String> = apps.iter().filter(|n| !TREE_BARRIERS.contains(&n.as_str())).cloned().collect();
    let roots = if o.grouped { app_roots(all, &parent_apps) } else { HashMap::new() };

    let mut order_keys: Vec<String> = Vec::new();
    let mut map: HashMap<String, Group> = HashMap::new();
    for p in all.iter().filter(|p| matches(p)) {
        let root = roots.get(&p.pid);
        let section = if !o.grouped {
            Section::Apps
        } else if root.is_some() {
            Section::Apps
        } else {
            section_of(p, &apps)
        };
        let group_name = root.cloned().unwrap_or_else(|| p.name.to_lowercase());
        let key = format!("g:{}:{}", section.id(), group_name);
        let g = map.entry(key.clone()).or_insert_with(|| {
            order_keys.push(key.clone());
            Group {
                key: key.clone(),
                section,
                label: p.name.clone(),
                procs: vec![],
                cpu: 0.0,
                memory: 0,
                disk_per_sec: 0,
                gpu: None,
                exe: None,
                protected: true,
            }
        });
        // The group shows the app's own name and icon, not a helper's.
        if p.name.to_lowercase() == group_name {
            if g.exe.is_none() {
                g.exe = p.exe.clone();
            }
            if p.window_title.is_none() && g.label != p.name && !g.procs.iter().any(|x| x.window_title.is_some()) {
                g.label = p.name.clone();
            }
        } else if g.procs.is_empty() {
            g.label = group_name.clone();
        }
        g.cpu += p.cpu;
        g.memory += p.memory;
        g.disk_per_sec += p.disk_per_sec;
        if let Some(v) = p.gpu {
            g.gpu = Some(g.gpu.unwrap_or(0.0).max(v));
        }
        g.protected &= p.protected;
        if let Some(t) = &p.window_title {
            g.label = t.clone();
        }
        g.procs.push(p.clone());
    }
    let mut groups: Vec<Group> = order_keys.into_iter().filter_map(|k| map.remove(&k)).collect();
    for g in &mut groups {
        if g.exe.is_none() {
            g.exe = g.procs.first().and_then(|p| p.exe.clone());
        }
        g.procs.sort_by(|a, b| {
            b.window_title.is_some().cmp(&a.window_title.is_some()).then(b.memory.cmp(&a.memory))
        });
    }
    sort_groups(&mut groups, o.sort_key, o.sort_desc);
    let order: HashMap<String, usize> = match o.frozen {
        Some(frozen) if !frozen.is_empty() => {
            groups.sort_by_key(|g| frozen.get(&g.key).copied().unwrap_or(usize::MAX));
            frozen.clone()
        }
        _ => groups.iter().enumerate().map(|(i, g)| (g.key.clone(), i)).collect(),
    };

    let mut out = Vec::new();
    let sections: &[Section] = if o.grouped { &[Section::Apps, Section::Background, Section::Windows] } else { &[Section::Apps] };
    for &s in sections {
        let list: Vec<&Group> = groups.iter().filter(|g| g.section == s).collect();
        if list.is_empty() {
            continue;
        }
        if o.grouped {
            out.push(Row::Heading { section: s, count: list.len() });
        }
        for g in list {
            out.push(Row::Group(g.clone()));
            if g.procs.len() > 1 && (o.expanded.contains(&g.key) || !q.is_empty()) {
                for p in &g.procs {
                    out.push(Row::Child { key: proc_key(p), p: p.clone() });
                }
            }
        }
    }
    (out, order)
}

fn sort_groups(groups: &mut [Group], key: &str, desc: bool) {
    groups.sort_by(|a, b| {
        let c = match key {
            "name" => a.label.to_lowercase().cmp(&b.label.to_lowercase()),
            "pid" => a.procs[0].pid.cmp(&b.procs[0].pid),
            "cpu" => a.cpu.total_cmp(&b.cpu),
            "memory" => a.memory.cmp(&b.memory),
            "disk" => a.disk_per_sec.cmp(&b.disk_per_sec),
            "gpu" => a.gpu.unwrap_or(0.0).total_cmp(&b.gpu.unwrap_or(0.0)),
            _ => std::cmp::Ordering::Equal,
        };
        let c = if desc { c.reverse() } else { c };
        c.then_with(|| a.key.cmp(&b.key))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: Option<u32>, name: &str, title: Option<&str>, start: u64) -> ProcessRow {
        ProcessRow {
            pid,
            parent_pid: ppid,
            name: name.into(),
            cpu: 1.0,
            memory: 10,
            disk_per_sec: 0,
            gpu: None,
            status: String::new(),
            start_time: start,
            protected: false,
            exe: Some(format!("C:\\Apps\\{name}")),
            window_title: title.map(Into::into),
            session: Some(1),
            user: Some("me".into()),
            threads: None,
        }
    }

    #[test]
    fn helpers_join_their_app_but_not_through_explorer() {
        let procs = vec![
            p(1, None, "explorer.exe", Some("File Explorer"), 1),
            p(2, Some(1), "app.exe", Some("My App"), 2),
            p(3, Some(2), "msedgewebview2.exe", None, 3),
            p(4, Some(3), "msedgewebview2.exe", None, 4),
            p(5, Some(1), "tool.exe", None, 5),
            // Recycled parent PID: started after the child, so not its parent.
            p(6, Some(2), "late.exe", None, 1),
        ];
        let expanded = HashSet::new();
        let (rows, _) = build(&procs, &Options { query: "", grouped: true, sort_key: "name", sort_desc: false, expanded: &expanded, frozen: None });
        let app = rows.iter().find_map(|r| match r { Row::Group(g) if g.label == "My App" => Some(g), _ => None }).unwrap();
        assert_eq!(app.procs.len(), 3);
        assert_eq!(app.section, Section::Apps);
        let tool = rows.iter().find_map(|r| match r { Row::Group(g) if g.label == "tool.exe" => Some(g), _ => None }).unwrap();
        assert_eq!(tool.section, Section::Background);
        assert!(rows.iter().any(|r| matches!(r, Row::Group(g) if g.label == "late.exe")));
    }

    #[test]
    fn frozen_order_survives_value_changes() {
        let mut procs = vec![p(1, None, "a.exe", None, 1), p(2, None, "b.exe", None, 2)];
        let expanded = HashSet::new();
        let o = |frozen| Options { query: "", grouped: false, sort_key: "cpu", sort_desc: true, expanded: &expanded, frozen };
        procs[0].cpu = 5.0;
        let (_, order) = build(&procs, &o(None));
        procs[1].cpu = 50.0;
        let (rows, _) = build(&procs, &o(Some(&order)));
        assert_eq!(rows[0].label(), "a.exe");
        let (rows, _) = build(&procs, &o(None));
        assert_eq!(rows[0].label(), "b.exe");
    }
}
