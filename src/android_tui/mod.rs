//! Android settings presentation. Every device operation runs on a pinned background target.
mod picker;
mod view;
use crate::{
    android::{self, Progress, Target, certificates, frida, preferences},
    input::Input,
};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};
pub use view::draw;
#[derive(Clone, Copy)]
pub enum Command {
    Refresh,
    Select(usize),
    Automatic,
    Panel(usize),
    Frida(usize),
    Certificate(usize),
    Confirm(bool),
    Cancel,
}
pub struct State {
    prefs: preferences::Store,
    pub devices: Vec<android::Device>,
    pub selected: usize,
    pub active: Option<String>,
    pub info: Option<android::Info>,
    pub frida: Option<frida::Status>,
    pub panel: usize,
    pub button: usize,
    pub certificate: Option<certificates::Certificate>,
    pub picker: Option<picker::Picker>,
    pub confirm: Option<certificates::Store>,
    pub yes: bool,
    pub message: String,
    pub error: bool,
    pub progress: Option<Progress>,
    job: Option<Job>,
    pub changed: Option<Option<String>>,
    pub loaded: bool,
}
struct Job {
    cancel: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Event>,
    worker: JoinHandle<()>,
}
enum Event {
    Progress(Progress),
    Done(Result<Reply, String>),
}
enum Reply {
    Refresh(
        Vec<android::Device>,
        Option<Box<(android::Info, frida::Status)>>,
        Option<String>,
    ),
    Selected(Option<String>),
    Certificate(certificates::Certificate),
    Message(String),
    Frida(String, frida::Status),
}
impl State {
    pub fn new(path: PathBuf) -> Self {
        let prefs = preferences::Store {
            path: path.with_file_name("android-device.json"),
        };
        Self {
            active: prefs.selected().ok().flatten(),
            prefs,
            devices: vec![],
            selected: 0,
            info: None,
            frida: None,
            panel: 0,
            button: 0,
            certificate: None,
            picker: None,
            confirm: None,
            yes: false,
            message: "r refresh devices · Enter select default device".into(),
            error: false,
            progress: None,
            job: None,
            changed: None,
            loaded: false,
        }
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn modal(&self) -> bool {
        self.picker.is_some() || self.confirm.is_some()
    }
    pub fn shutdown(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            let _ = job.worker.join();
        }
    }
    fn start(
        &mut self,
        label: &str,
        work: impl FnOnce(&AtomicBool, android::Observer<'_>) -> Result<Reply> + Send + 'static,
    ) {
        if self.busy() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let signal = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.message = label.into();
        self.error = false;
        self.progress = Some(Progress {
            stage: label.into(),
            fraction: None,
        });
        let worker = std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let result = work(&signal, &mut |p| {
                let _ = progress_tx.send(Event::Progress(p));
            })
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Event::Done(result));
        });
        self.job = Some(Job {
            cancel,
            receiver: rx,
            worker,
        });
    }
    pub fn poll(&mut self) {
        let mut events = self
            .job
            .as_ref()
            .map(|j| j.receiver.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        if let Some(job) = &self.job
            && job.worker.is_finished()
        {
            events.extend(job.receiver.try_iter());
            if !events.iter().any(|e| matches!(e, Event::Done(_))) {
                events.push(Event::Done(Err(
                    "Android operation stopped unexpectedly".into()
                )));
            }
        }
        for event in events {
            match event {
                Event::Progress(p) => self.progress = Some(p),
                Event::Done(result) => {
                    if let Some(job) = self.job.take() {
                        let _ = job.worker.join();
                    }
                    self.progress = None;
                    match result {
                        Err(e) => {
                            self.message = e;
                            self.error = true;
                        }
                        Ok(Reply::Refresh(devices, details, error)) => {
                            self.devices = devices;
                            self.selected = self.selected.min(self.devices.len().saturating_sub(1));
                            self.loaded = true;
                            if let Some(details) = details {
                                let (info, frida) = *details;
                                self.info = Some(info);
                                self.frida = Some(frida);
                            } else {
                                self.info = None;
                                self.frida = None;
                            }
                            self.error = error.is_some();
                            self.message =
                                error.unwrap_or_else(|| "Device information refreshed".into());
                        }
                        Ok(Reply::Selected(serial)) => {
                            self.active = serial.clone();
                            self.changed = Some(serial);
                            self.info = None;
                            self.frida = None;
                            self.action(Command::Refresh);
                        }
                        Ok(Reply::Certificate(info)) => {
                            self.message =
                                "Certificate ready · choose user or root installation".into();
                            self.certificate = Some(info);
                        }
                        Ok(Reply::Frida(message, status)) => {
                            self.frida = Some(status);
                            self.message = message;
                            self.error = false;
                        }
                        Ok(Reply::Message(message)) => {
                            self.message = message;
                            self.error = false;
                        }
                    }
                }
            }
        }
    }
    pub fn action(&mut self, command: Command) {
        if matches!(command, Command::Cancel) {
            if let Some(job) = &self.job {
                job.cancel.store(true, Ordering::Relaxed);
                self.message =
                    "Cancellation requested · an in-progress CA mount transaction finishes safely"
                        .into();
            }
            self.picker = None;
            self.confirm = None;
            return;
        }
        if self.busy() || self.picker.is_some() {
            return;
        }
        if self.confirm.is_some() && !matches!(command, Command::Confirm(_)) {
            return;
        }
        match command {
            Command::Refresh => {
                let prefs = self.prefs.clone();
                self.start("Reading adb devices and versions", move |cancel, notify| {
                    let devices = android::list(cancel)?;
                    android::progress(notify, "Reading selected device information", None);
                    let details = (|| {
                        let target = Target::connect(prefs.resolve(None)?.as_deref(), cancel)?;
                        let info = target.info(cancel)?;
                        let frida = frida::status(&target, cancel)?;
                        Ok::<_, anyhow::Error>(Box::new((info, frida)))
                    })();
                    android::check(cancel)?;
                    Ok(match details {
                        Ok(info) => Reply::Refresh(devices, Some(info), None),
                        Err(e) => Reply::Refresh(devices, None, Some(format!("{e:#}"))),
                    })
                });
            }
            Command::Select(index) => {
                let Some(device) = self.devices.get(index).cloned() else {
                    return;
                };
                self.selected = index;
                let prefs = self.prefs.clone();
                self.start("Selecting Android device", move |cancel, _| {
                    Target::connect(Some(&device.serial), cancel)?;
                    prefs.select(Some(&device.serial))?;
                    Ok(Reply::Selected(Some(device.serial)))
                });
            }
            Command::Automatic => {
                let prefs = self.prefs.clone();
                self.start("Restoring automatic device selection", move |_, _| {
                    prefs.select(None)?;
                    Ok(Reply::Selected(None))
                });
            }
            Command::Panel(panel) => {
                self.panel = panel.min(2);
                self.button = 0;
            }
            Command::Frida(button) => {
                let serial = self.info.as_ref().map(|i| i.serial.clone());
                if serial.is_none() {
                    self.message = "Select and refresh an authorized device first".into();
                    self.error = true;
                    return;
                }
                self.start("Preparing Frida operation", move |cancel, notify| {
                    let target = Target::connect(serial.as_deref(), cancel)?;
                    let message = match button {
                        0 => frida::install(&target, None, cancel, notify)?,
                        1 => frida::start(&target, cancel)?,
                        _ => frida::stop(&target, cancel)?,
                    };
                    let status = frida::status(&target, cancel)?;
                    Ok(Reply::Frida(message, status))
                });
            }
            Command::Certificate(0) => match picker::Picker::new() {
                Ok(picker) => self.picker = Some(picker),
                Err(e) => {
                    self.message = e.to_string();
                    self.error = true;
                }
            },
            Command::Certificate(button) => {
                if self.certificate.is_none() || self.info.is_none() {
                    self.message = "Select a device and CA certificate first".into();
                    self.error = true;
                    return;
                }
                self.confirm = Some(if button == 1 {
                    certificates::Store::User
                } else {
                    certificates::Store::System
                });
                self.yes = false;
            }
            Command::Confirm(yes) => {
                let Some(store) = self.confirm.take() else {
                    return;
                };
                if !yes {
                    return;
                }
                let path = self.certificate.as_ref().unwrap().path.clone();
                let serial = self.info.as_ref().unwrap().serial.clone();
                self.start("Installing CA certificate", move |cancel, notify| {
                    let target = Target::connect(Some(&serial), cancel)?;
                    Ok(Reply::Message(
                        certificates::install(&target, &path, store, cancel, notify)?.message,
                    ))
                });
            }
            Command::Cancel => {}
        }
    }
    pub fn paste(&mut self, text: &str) {
        if let Some(p) = &mut self.picker {
            p.path.insert(text);
            p.typing = true;
        }
    }
    pub fn key(&mut self, key: KeyEvent) -> bool {
        if let Some(picker) = &mut self.picker {
            if key.code == KeyCode::Esc {
                self.picker = None;
                return true;
            }
            match picker.key(key) {
                Ok(Some(path)) => {
                    self.picker = None;
                    self.start("Validating selected CA certificate", move |cancel, _| {
                        Ok(Reply::Certificate(
                            certificates::prepare(&path, cancel)?.info,
                        ))
                    });
                }
                Err(e) => {
                    self.message = e.to_string();
                    self.error = true;
                }
                _ => {}
            }
            return true;
        }
        if self.confirm.is_some() {
            match key.code {
                KeyCode::Left | KeyCode::Right | KeyCode::Tab => self.yes = !self.yes,
                KeyCode::Enter => self.action(Command::Confirm(self.yes)),
                KeyCode::Char('y') => self.action(Command::Confirm(true)),
                KeyCode::Esc | KeyCode::Char('n') => self.action(Command::Confirm(false)),
                _ => {}
            }
            return true;
        }
        if self.busy() {
            if key.code == KeyCode::Esc {
                self.action(Command::Cancel);
                return true;
            }
            return !matches!(key.code, KeyCode::Char('m' | 'q') | KeyCode::F(10));
        }
        match key.code {
            KeyCode::Tab => {
                self.panel = (self.panel + 1) % 3;
                self.button = 0;
            }
            KeyCode::Up => {
                if self.panel == 0 {
                    self.selected = self.selected.saturating_sub(1);
                } else {
                    self.button = self.button.saturating_sub(1);
                }
            }
            KeyCode::Down => {
                if self.panel == 0 {
                    self.selected = (self.selected + 1).min(self.devices.len().saturating_sub(1));
                } else {
                    self.button = (self.button + 1).min(2);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.action(match self.panel {
                0 => Command::Select(self.selected),
                1 => Command::Frida(self.button),
                _ => Command::Certificate(self.button),
            }),
            KeyCode::Char('r') => self.action(Command::Refresh),
            KeyCode::Char('a') => self.action(Command::Automatic),
            _ => return false,
        }
        true
    }
    pub fn hint(&self) -> &'static str {
        if self.picker.is_some() {
            "↑↓ select  enter open/choose  g path  backspace parent  esc cancel"
        } else if self.confirm.is_some() {
            "←→ choose  enter confirm  esc cancel"
        } else if self.busy() {
            "esc cancel operation  m navigation"
        } else {
            "tab module  ↑↓ select  enter activate  r refresh  a automatic  shift+tab settings"
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            let _ = job.worker.join();
        }
    }
}
