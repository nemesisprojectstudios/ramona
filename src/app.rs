//! egui front end: tabs for process attach, live memory table, offsetmaps,
//! and settings.

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, name: &str, ppid: u32, privileged: bool) -> ProcessInfo {
        ProcessInfo {
            pid,
            name: name.to_string(),
            ppid,
            privileged,
        }
    }

    #[test]
    fn filter_and_exclusions() {
        let procs = vec![
            proc(1, "init", 0, true),
            proc(10, "steam", 1, false),
            proc(11, "game", 10, false),
            proc(12, "helper", 11, false),
            proc(13, "steamwebhelper", 10, false),
        ];
        assert_eq!(visible_processes(&procs, "", false, false).len(), 5);

        assert_eq!(
            visible_processes(&procs, "steam", false, false)
                .iter()
                .map(|p| p.pid)
                .collect::<Vec<_>>(),
            vec![10, 13]
        );

        let privs = visible_processes(&procs, "", true, false);
        assert!(!privs.iter().any(|p| p.pid == 1));
        assert_eq!(privs.len(), 4);

        let tops = visible_processes(&procs, "", false, true);
        assert_eq!(tops.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![1]);

        let both = visible_processes(&procs, "", true, true).is_empty();
        assert!(both);
    }

    #[test]
    fn columns_grow_with_width() {
        assert_eq!(column_count(0.0), 1);
        assert_eq!(column_count(260.0), 1);
        assert_eq!(column_count(781.0), 3);
        assert_eq!(column_count(10_000.0), 38);
    }
}

use std::time::{Duration, Instant};

use eframe::egui;

use crate::offsetmap::{self, OffsetMap};
use crate::platform::{self, Process, ProcessInfo};
use crate::settings::Settings;
use crate::value::{self, ValType};

const BTN: [f32; 2] = [96.0, 24.0];
const BTN_SMALL: [f32; 2] = [64.0, 24.0];
const BTN_TAB: [f32; 2] = [130.0, 28.0];

pub fn run() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 660.0])
            .with_title(format!("ramona v{}", env!("CARGO_PKG_VERSION"))),
        ..Default::default()
    };
    eframe::run_native("ramona", options, Box::new(|_cc| Ok(Box::new(App::new()))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Process,
    Memory,
    Offsetmaps,
    Settings,
}

#[derive(Clone, Debug)]
struct Entry {
    label: String,
    addr_or_offset: u64,
    vtype: ValType,
    value: String,
    edit: String,
}

/// An attach running on a background thread so the GUI (and a possible
/// polkit password prompt) cannot freeze the window.
struct PendingAttach {
    pid: u32,
    started: Instant,
    rx: std::sync::mpsc::Receiver<Result<Process, String>>,
}

struct App {
    tab: Tab,
    procs: Vec<ProcessInfo>,
    filter: String,
    pid_input: String,
    process: Option<Process>,
    pending: Option<PendingAttach>,
    attached_name: String,
    entries: Vec<Entry>,
    manual_input: String,
    manual_type: ValType,
    base_input: String,
    maps: Vec<String>,
    active_map: Option<OffsetMap>,
    load_path: String,
    map_filter: String,
    auto_refresh: bool,
    interval: f32,
    last_poll: Instant,
    status: String,
    settings: Settings,
}

impl Entry {
    fn effective_addr(&self, base: Option<u64>) -> u64 {
        match base {
            Some(base) => base.wrapping_add(self.addr_or_offset),
            None => self.addr_or_offset,
        }
    }
}

impl App {
    fn new() -> App {
        App {
            tab: Tab::Process,
            maps: offsetmap::list_stored(),
            interval: 0.5,
            last_poll: Instant::now(),
            status: "Not attached. Open the Processes tab and attach to a process.".to_string(),
            settings: Settings::load(),
            ..empty_state()
        }
    }

    fn base(&self) -> Option<u64> {
        if self.active_map.is_some() {
            value::parse_addr(&self.base_input).ok()
        } else {
            None
        }
    }

    fn set_status(&mut self, s: impl Into<String>) {
        self.status = s.into();
    }

    fn refresh_processes(&mut self) {
        match platform::list_processes() {
            Ok(procs) => {
                self.set_status(format!("{} processes found", procs.len()));
                self.procs = procs;
            }
            Err(e) => self.set_status(format!("error: {e}")),
        }
    }

    /// Starts the attach on a worker thread; `poll_attach` picks up the
    /// result so pkexec/polkit can block without freezing the GUI.
    fn attach(&mut self, pid: u32) {
        if self.pending.is_some() {
            self.set_status("already attaching — please wait for polkit");
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(Process::open(pid));
        });
        self.pending = Some(PendingAttach {
            pid,
            started: Instant::now(),
            rx,
        });
        self.set_status(format!(
            "attaching to pid {pid} — waiting for polkit authorization…"
        ));
    }

    fn poll_attach(&mut self) {
        let Some(pending) = &self.pending else {
            return;
        };
        match pending.rx.try_recv() {
            Ok(Ok(process)) => {
                let pid = pending.pid;
                let name = self
                    .procs
                    .iter()
                    .find(|p| p.pid == pid)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| pid.to_string());
                let ro = process.read_only();
                self.pending = None;
                self.attached_name = name;
                self.process = Some(process);
                self.tab = Tab::Memory;
                self.set_status(format!(
                    "attached to pid {pid} ({}){}",
                    self.attached_name,
                    if ro { " [read-only]" } else { "" }
                ));
            }
            Ok(Err(e)) => {
                let pid = pending.pid;
                self.pending = None;
                self.set_status(format!("error attaching to pid {pid}: {e}"));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                let secs = pending.started.elapsed().as_secs();
                if secs >= 10 {
                    self.set_status(format!(
                        "attaching to pid {} — still waiting for polkit \
                         authorization ({secs}s)…",
                        pending.pid
                    ));
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let pid = pending.pid;
                self.pending = None;
                self.set_status(format!("attach to pid {pid} failed (worker lost)"));
            }
        }
    }

    fn detach(&mut self) {
        self.process = None;
        self.pending = None;
        self.attached_name.clear();
        self.set_status("detached");
    }

    fn activate_map(&mut self, mut map: OffsetMap) {
        if map.name.is_empty() {
            map.name = "offsetmap".to_string();
        }
        self.entries = map
            .entries
            .iter()
            .map(|e| Entry {
                label: format!("{}::{}", e.group, e.field),
                addr_or_offset: e.offset,
                vtype: e.vtype,
                value: "—".to_string(),
                edit: String::new(),
            })
            .collect();
        self.active_map = Some(map);
        self.base_input = "0x0".to_string();
        self.map_filter.clear();
        self.tab = Tab::Memory;
        self.maps = offsetmap::list_stored();
        let count = self.entries.len();
        self.set_status(format!("offsetmap active with {count} entries"));
    }

    fn load_map_file(&mut self) {
        let path = self.load_path.trim().to_string();
        let result = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {path}: {e}"))
            .and_then(|text| OffsetMap::detect_and_parse(&text));
        match result {
            Ok(mut map) => {
                if map.name.is_empty() {
                    map.name = std::path::Path::new(&path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "offsetmap".to_string());
                }
                if let Err(e) = offsetmap::save_stored(&map) {
                    self.set_status(format!("loaded, but not persisted: {e}"));
                } else {
                    self.set_status(format!("loaded and saved offsetmap \"{}\"", map.name));
                }
                self.activate_map(map);
            }
            Err(e) => self.set_status(format!("error: {e}")),
        }
    }

    fn load_map_stored(&mut self, name: &str) {
        match offsetmap::load_stored(name) {
            Ok(map) => self.activate_map(map),
            Err(e) => self.set_status(format!("error: {e}")),
        }
    }

    fn delete_map_stored(&mut self, name: &str) {
        match offsetmap::delete_stored(name) {
            Ok(()) => {
                self.maps = offsetmap::list_stored();
                self.set_status(format!("deleted \"{name}\""));
            }
            Err(e) => self.set_status(format!("error: {e}")),
        }
    }

    fn refresh_values(&mut self) {
        let Some(process) = &self.process else {
            self.set_status("not attached");
            return;
        };
        let base = self.base();
        let mut readable = 0usize;
        for entry in &mut self.entries {
            let addr = entry.effective_addr(base);
            let mut buf = [0u8; 8];
            let size = entry.vtype.size();
            entry.value = match process.read(addr, &mut buf[..size]) {
                Ok(()) => {
                    readable += 1;
                    value::format(entry.vtype, &buf)
                }
                Err(_) => "unreadable".to_string(),
            };
        }
        if !self.entries.is_empty() && readable == 0 {
            self.set_status(format!(
                "0/{} values readable — the addresses are not mapped in the \
                 target; with a map, check the module base (CLI: ramona \
                 regions <pid> lists valid ranges)",
                self.entries.len()
            ));
        }
    }

    fn write_entry(&mut self, idx: usize) {
        let base = self.base();
        let Some(process) = &self.process else {
            self.set_status("not attached");
            return;
        };
        let entry = &self.entries[idx];
        let addr = entry.effective_addr(base);
        match value::parse(entry.vtype, &entry.edit) {
            Ok(bytes) => {
                let size = entry.vtype.size();
                if let Err(e) = process.write(addr, &bytes[..size]) {
                    self.set_status(format!("error: {e}"));
                } else {
                    self.set_status(format!("wrote {} to {addr:#x}", entry.edit.trim()));
                }
            }
            Err(e) => self.set_status(format!("error: {e}")),
        }
    }

    fn add_manual_entry(&mut self) {
        match value::parse_addr(&self.manual_input) {
            Ok(addr) => {
                self.entries.push(Entry {
                    label: format!("@{addr:#x}"),
                    addr_or_offset: addr,
                    vtype: self.manual_type,
                    value: "—".to_string(),
                    edit: String::new(),
                });
                self.manual_input.clear();
            }
            Err(e) => self.set_status(format!("error: {e}")),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.poll_attach();
        if self.auto_refresh
            && self.process.is_some()
            && self.last_poll.elapsed().as_secs_f32() >= self.interval
        {
            self.refresh_values();
            self.last_poll = Instant::now();
        }
        let wait = if self.pending.is_some() {
            0.2
        } else if self.auto_refresh {
            self.interval.max(0.05)
        } else {
            1.0
        };
        ctx.request_repaint_after(Duration::from_secs_f32(wait));
    }

    fn button(ui: &mut egui::Ui, label: &str) -> egui::Response {
        ui.add_sized(BTN, egui::Button::new(label))
    }

    fn button_small(ui: &mut egui::Ui, label: &str) -> egui::Response {
        ui.add_sized(BTN_SMALL, egui::Button::new(label))
    }

    fn type_combo(ui: &mut egui::Ui, id_salt: &str, selected: &mut ValType) {
        egui::ComboBox::from_id_salt(id_salt)
            .width(64.0)
            .selected_text(selected.name())
            .show_ui(ui, |ui| {
                for t in ValType::ALL {
                    ui.selectable_value(selected, t, t.name());
                }
            });
    }

    fn process_tab(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [180.0, BTN[1]],
                egui::TextEdit::singleline(&mut self.filter).hint_text("filter by name"),
            );
            if Self::button(ui, "Refresh").clicked() {
                self.refresh_processes();
            }
            if Self::button(ui, "Settings").clicked() {
                self.tab = Tab::Settings;
            }
            let s = &self.settings;
            if s.safe_mode {
                ui.weak("safe mode active");
            } else if s.exclude_privileged || s.exclude_children {
                ui.weak("filters active (see Settings)");
            }
        });
        if self.procs.is_empty() {
            ui.add_space(4.0);
            ui.label("No processes listed yet — press Refresh.");
        }
        let visible = visible_processes(
            &self.procs,
            &self.filter,
            self.settings.effective_exclude_privileged(),
            self.settings.effective_exclude_children(),
        );
        let cols = column_count(ui.available_width());
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Grid::new(("proc_table", cols))
                    .striped(true)
                    .min_col_width(220.0)
                    .show(ui, |ui| {
                        for chunk in visible.chunks(cols) {
                            for p in chunk {
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [56.0, 18.0],
                                        egui::Label::new(
                                            egui::RichText::new(p.pid.to_string()).weak(),
                                        ),
                                    );
                                    ui.add_sized(
                                        [120.0, 18.0],
                                        egui::Label::new(&p.name).truncate(),
                                    );
                                    if Self::button_small(ui, "Attach").clicked() {
                                        self.attach(p.pid);
                                    }
                                });
                            }
                            ui.end_row();
                        }
                    });
            });
        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Attach by PID:");
            ui.add_sized(
                [120.0, BTN[1]],
                egui::TextEdit::singleline(&mut self.pid_input),
            );
            if Self::button(ui, "Attach").clicked() {
                if let Ok(pid) = self.pid_input.trim().parse::<u32>() {
                    self.attach(pid);
                } else {
                    self.set_status("error: invalid PID");
                }
            }
        });
    }

    fn memory_tab(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        if self.process.is_none() {
            ui.label("Not attached to any process. Open the Processes tab first.");
            return;
        }
        ui.horizontal(|ui| {
            ui.label(format!(
                "pid {} ({})",
                self.process.as_ref().map(|p| p.pid()).unwrap_or(0),
                self.attached_name
            ));
            if self.process.as_ref().is_some_and(|p| p.read_only()) {
                ui.weak("[read-only]");
            }
            if Self::button(ui, "Detach").clicked() {
                self.detach();
            }
            ui.separator();
            ui.checkbox(&mut self.auto_refresh, "Auto");
            ui.add(
                egui::Slider::new(&mut self.interval, 0.1..=2.0)
                    .text("interval (s)")
                    .smart_aim(false),
            );
            if Self::button(ui, "Refresh").clicked() {
                self.refresh_values();
            }
        });

        if self.active_map.is_some() {
            ui.horizontal(|ui| {
                ui.label("Module base:");
                ui.add_sized(
                    [140.0, BTN[1]],
                    egui::TextEdit::singleline(&mut self.base_input),
                );
                ui.label(format!(
                    "addresses = base + offset · {} entries",
                    self.entries.len()
                ));
                if Self::button(ui, "Unload map").clicked() {
                    self.active_map = None;
                    self.entries.clear();
                    self.set_status("offsetmap unloaded (manual mode)");
                }
            });
        }

        ui.add_space(4.0);
        ui.separator();

        let map_mode = self.active_map.is_some();
        if map_mode {
            ui.horizontal(|ui| {
                ui.add_sized(
                    [180.0, BTN[1]],
                    egui::TextEdit::singleline(&mut self.map_filter).hint_text("filter entries"),
                );
            });
        } else {
            ui.horizontal(|ui| {
                ui.label("Address:");
                ui.add_sized(
                    [160.0, BTN[1]],
                    egui::TextEdit::singleline(&mut self.manual_input).hint_text("0x… or decimal"),
                );
                ui.label("Type:");
                Self::type_combo(ui, "manual_type", &mut self.manual_type);
                if Self::button(ui, "Add").clicked() {
                    self.add_manual_entry();
                }
            });
        }

        let base = self.base();
        let filter_lc = self.map_filter.to_lowercase();
        let rows: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !map_mode || filter_lc.is_empty() || e.label.to_lowercase().contains(&filter_lc)
            })
            .map(|(i, _)| i)
            .collect();

        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Grid::new("mem_table")
                    .striped(true)
                    .min_col_width(60.0)
                    .show(ui, |ui| {
                        ui.strong("Name");
                        ui.strong(if map_mode { "Offset" } else { "Address" });
                        if map_mode {
                            ui.strong("Address");
                        }
                        ui.strong("Type");
                        ui.strong("Value");
                        ui.strong("Edit");
                        ui.strong("");
                        ui.end_row();

                        for idx in rows {
                            let Some(entry) = self.entries.get_mut(idx) else {
                                continue;
                            };
                            let addr = entry.effective_addr(base);
                            ui.label(&entry.label);
                            if map_mode {
                                ui.label(format!("{:#x}", entry.addr_or_offset));
                                ui.label(format!("{addr:#x}"));
                            } else {
                                ui.label(format!("{addr:#x}"));
                            }
                            Self::type_combo(ui, &format!("t{idx}"), &mut entry.vtype);
                            ui.label(egui::RichText::new(&entry.value).monospace());
                            ui.add_sized(
                                [150.0, BTN[1]],
                                egui::TextEdit::singleline(&mut entry.edit),
                            );
                            if Self::button_small(ui, "Set").clicked() {
                                self.write_entry(idx);
                            }
                            if Self::button_small(ui, "X").clicked() {
                                self.entries.remove(idx);
                                break;
                            }
                            ui.end_row();
                        }
                    });
            });
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.strong("Process list filters (saved between sessions)");
        ui.add_space(2.0);
        let mut s = self.settings.clone();
        let before = s.clone();
        let mut excl_privileged = s.effective_exclude_privileged();
        let mut excl_children = s.effective_exclude_children();
        ui.add_enabled(
            !s.safe_mode,
            egui::Checkbox::new(
                &mut excl_privileged,
                "Exclude root-owned / OS system processes",
            ),
        );
        ui.add_enabled(
            !s.safe_mode,
            egui::Checkbox::new(
                &mut excl_children,
                "Exclude child processes of other listed processes",
            ),
        );
        if !s.safe_mode {
            s.exclude_privileged = excl_privileged;
            s.exclude_children = excl_children;
        }
        ui.add_space(8.0);
        ui.separator();
        ui.checkbox(&mut s.safe_mode, "Safe mode");
        ui.weak(
            "Safe mode forces both filters ON and locks them until disabled. \
             Filtered processes cannot be attached or modified through ramona's \
             process list.",
        );
        if s != before {
            match s.save() {
                Ok(()) => {
                    self.settings = s;
                    self.set_status("settings saved");
                }
                Err(e) => self.set_status(format!("settings not saved: {e}")),
            }
        }
    }

    fn offsetmap_tab(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.strong("Load offsetmap file");
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [420.0, BTN[1]],
                egui::TextEdit::singleline(&mut self.load_path)
                    .hint_text("path to offsets.json-style file"),
            );
            if Self::button(ui, "Load").clicked() {
                self.load_map_file();
            }
        });
        ui.add_space(8.0);
        ui.separator();
        ui.strong("Stored offsetmaps (persisted between sessions)");
        ui.add_space(2.0);
        if Self::button(ui, "Reload list").clicked() {
            self.maps = offsetmap::list_stored();
        }
        let names = self.maps.clone();
        if names.is_empty() {
            ui.label("No stored offsetmaps yet.");
        }
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for name in names {
                    ui.horizontal(|ui| {
                        ui.label(&name);
                        if Self::button_small(ui, "Load").clicked() {
                            self.load_map_stored(&name);
                        }
                        if Self::button_small(ui, "Delete").clicked() {
                            self.delete_map_stored(&name);
                        }
                    });
                }
            });
        if let Some(active) = &self.active_map {
            ui.separator();
            ui.strong(format!("Active: {}", active.name));
            ui.label(format!("{} entries", active.entries.len()));
            for (k, v) in active.meta.iter().take(8) {
                ui.label(format!("{k}: {v}"));
            }
        }
    }
}

fn empty_state() -> App {
    App {
        tab: Tab::Process,
        procs: Vec::new(),
        filter: String::new(),
        pid_input: String::new(),
        process: None,
        pending: None,
        attached_name: String::new(),
        entries: Vec::new(),
        manual_input: String::new(),
        manual_type: ValType::U64,
        base_input: String::new(),
        maps: Vec::new(),
        active_map: None,
        load_path: String::new(),
        map_filter: String::new(),
        auto_refresh: false,
        interval: 0.5,
        last_poll: Instant::now(),
        status: String::new(),
        settings: Settings::default(),
    }
}

/// Processes shown in the Processes tab: name filter, then the settings
/// exclusions. With `exclude_children`, any process whose parent is in the
/// listed set is hidden — only parentless processes (orphans / top of tree)
/// remain.
pub fn visible_processes(
    procs: &[ProcessInfo],
    filter: &str,
    exclude_privileged: bool,
    exclude_children: bool,
) -> Vec<ProcessInfo> {
    let filter_lc = filter.to_lowercase();
    procs
        .iter()
        .filter(|p| !(exclude_privileged && p.privileged))
        .filter(|p| filter_lc.is_empty() || p.name.to_lowercase().contains(&filter_lc))
        .filter(|p| !exclude_children || !procs.iter().any(|q| q.pid == p.ppid))
        .cloned()
        .collect()
}

/// How many process cells fit into `avail` pixels (each cell reserves
/// ~260 px: pid + name + Attach button + spacing).
fn column_count(avail: f32) -> usize {
    ((avail / 260.0).floor() as usize).max(1)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.strong("ramona");
                ui.separator();
                for (name, tab) in [
                    ("Processes", Tab::Process),
                    ("Memory", Tab::Memory),
                    ("Offsetmaps", Tab::Offsetmaps),
                    ("Settings", Tab::Settings),
                ] {
                    let active = self.tab == tab;
                    let mut text = egui::RichText::new(name);
                    if active {
                        text = text.strong();
                    }
                    if ui.add_sized(BTN_TAB, egui::Button::new(text)).clicked() {
                        self.tab = tab;
                    }
                }
            });
            ui.add_space(2.0);
        });

        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.add_space(2.0);
            ui.weak(egui::RichText::new(&self.status));
            ui.add_space(2.0);
        });

        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Process => self.process_tab(ui),
            Tab::Memory => self.memory_tab(ui),
            Tab::Offsetmaps => self.offsetmap_tab(ui),
            Tab::Settings => self.settings_tab(ui),
        });
    }
}
