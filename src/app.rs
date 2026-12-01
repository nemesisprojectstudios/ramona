//! egui front end: tabs for process attach, live memory table, offsetmaps.

use std::time::{Duration, Instant};

use eframe::egui;

use crate::offsetmap::{self, OffsetMap};
use crate::platform::{self, Process, ProcessInfo};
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
}

#[derive(Clone, Debug)]
struct Entry {
    label: String,
    addr_or_offset: u64,
    vtype: ValType,
    value: String,
    edit: String,
}

struct App {
    tab: Tab,
    procs: Vec<ProcessInfo>,
    filter: String,
    pid_input: String,
    process: Option<Process>,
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

    fn attach(&mut self, pid: u32) {
        match Process::open(pid) {
            Ok(p) => {
                let name = self
                    .procs
                    .iter()
                    .find(|p| p.pid == pid)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| pid.to_string());
                self.set_status(format!("attached to pid {pid} ({name})"));
                self.attached_name = name;
                self.process = Some(p);
            }
            Err(e) => self.set_status(format!("error: {e}")),
        }
    }

    fn detach(&mut self) {
        self.process = None;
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
            .and_then(|text| OffsetMap::from_offsets_json(&text));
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
        for entry in &mut self.entries {
            let addr = entry.effective_addr(base);
            let mut buf = [0u8; 8];
            let size = entry.vtype.size();
            entry.value = match process.read(addr, &mut buf[..size]) {
                Ok(()) => value::format(entry.vtype, &buf),
                Err(_) => "unreadable".to_string(),
            };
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
        if self.auto_refresh
            && self.process.is_some()
            && self.last_poll.elapsed().as_secs_f32() >= self.interval
        {
            self.refresh_values();
            self.last_poll = Instant::now();
        }
        let wait = if self.auto_refresh {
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
        });
        if self.procs.is_empty() {
            ui.add_space(4.0);
            ui.label("No processes listed yet — press Refresh.");
        }
        let visible: Vec<ProcessInfo> = self
            .procs
            .iter()
            .filter(|p| p.name.to_lowercase().contains(&self.filter.to_lowercase()))
            .cloned()
            .collect();
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Grid::new("proc_table")
                    .striped(true)
                    .min_col_width(80.0)
                    .show(ui, |ui| {
                        ui.strong("PID");
                        ui.strong("Name");
                        ui.strong("");
                        ui.end_row();
                        for p in visible {
                            ui.label(p.pid.to_string());
                            ui.label(&p.name);
                            if Self::button_small(ui, "Attach").clicked() {
                                self.attach(p.pid);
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
    }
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
        });
    }
}
