use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, RichText};

use crate::capture::{list_monitors, Monitor};
use crate::recorder::{spawn_recorder, RecorderEvent, RecordingSettings, VideoFormat};
use crate::update::{self, ReleaseInfo, UpdateConfig, UpdateEvent};

pub struct KadrinApp {
    monitors: Vec<Monitor>,
    selected_monitor: usize,
    output_dir: PathBuf,
    output_format: VideoFormat,
    halo_enabled: bool,
    active_recording: Option<ActiveRecording>,
    started_at: Option<Instant>,
    stopped_at: Option<Instant>,
    frame_count: usize,
    status: String,
    error: Option<String>,
    last_saved: Option<PathBuf>,
    update_dialog: UpdateDialog,
    pending_update: Option<ReleaseInfo>,
    update_events: Option<Receiver<UpdateEvent>>,
    update_check_in_progress: bool,
    update_config: UpdateConfig,
}

struct ActiveRecording {
    stop: Arc<AtomicBool>,
    events: Receiver<RecorderEvent>,
    stop_requested: bool,
}

#[derive(Clone)]
enum UpdateDialog {
    Hidden,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        downloaded: u64,
        total: u64,
    },
    Failed {
        release: ReleaseInfo,
        message: String,
    },
}

impl UpdateDialog {
    fn is_hidden(&self) -> bool {
        matches!(self, Self::Hidden)
    }
}

enum UpdateAction {
    Download,
    Later,
    Ignore,
    Retry,
    Close,
}

impl KadrinApp {
    pub fn new() -> Self {
        let monitors = list_monitors().unwrap_or_default();
        let output_dir = dirs::video_dir()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let status = if monitors.is_empty() {
            "No displays were found.".to_string()
        } else {
            "Ready to record.".to_string()
        };
        let update_config = UpdateConfig::load();
        let (update_tx, update_rx) = mpsc::channel();
        update::spawn_update_check(update_config.ignored_version.clone(), update_tx);

        Self {
            monitors,
            selected_monitor: 0,
            output_dir,
            output_format: VideoFormat::Mp4,
            halo_enabled: true,
            active_recording: None,
            started_at: None,
            stopped_at: None,
            frame_count: 0,
            status,
            error: None,
            last_saved: None,
            update_dialog: UpdateDialog::Hidden,
            pending_update: None,
            update_events: Some(update_rx),
            update_check_in_progress: true,
            update_config,
        }
    }

    fn is_recording(&self) -> bool {
        self.active_recording.is_some()
    }

    fn is_finalizing(&self) -> bool {
        self.active_recording
            .as_ref()
            .is_some_and(|recording| recording.stop_requested)
    }

    fn start_recording(&mut self) {
        let Some(monitor) = self.monitors.get(self.selected_monitor).cloned() else {
            self.error = Some("Select an available display first.".to_string());
            return;
        };
        if !self.output_dir.is_dir() {
            self.error =
                Some("The output folder does not exist. Choose another folder.".to_string());
            return;
        }

        let (events_tx, events_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        spawn_recorder(
            RecordingSettings {
                monitor,
                output_dir: self.output_dir.clone(),
                halo_enabled: self.halo_enabled,
                format: self.output_format,
            },
            stop.clone(),
            events_tx,
        );

        self.active_recording = Some(ActiveRecording {
            stop,
            events: events_rx,
            stop_requested: false,
        });
        self.started_at = Some(Instant::now());
        self.stopped_at = None;
        self.frame_count = 0;
        self.last_saved = None;
        self.error = None;
        self.status = "Recording…".to_string();
    }

    fn stop_recording(&mut self) {
        if let Some(recording) = &mut self.active_recording {
            recording.stop.store(true, Ordering::Relaxed);
            recording.stop_requested = true;
            self.stopped_at = Some(Instant::now());
            self.status = "Finalizing video…".to_string();
        }
    }

    fn poll_recorder(&mut self) {
        let events: Vec<RecorderEvent> = self
            .active_recording
            .as_ref()
            .map(|recording| recording.events.try_iter().collect())
            .unwrap_or_default();

        for event in events {
            match event {
                RecorderEvent::Progress(frames) => self.frame_count = frames,
                RecorderEvent::Finished(path) => {
                    self.active_recording = None;
                    self.last_saved = Some(path.clone());
                    self.error = None;
                    self.status = format!("Saved to {}", path.display());
                }
                RecorderEvent::Failed(error) => {
                    self.active_recording = None;
                    self.stopped_at = Some(Instant::now());
                    self.error = Some(error);
                    self.status = "Recording failed.".to_string();
                }
            }
        }
    }

    fn start_update_check(&mut self) {
        if self.update_check_in_progress {
            return;
        }
        let (events_tx, events_rx) = mpsc::channel();
        update::spawn_update_check(self.update_config.ignored_version.clone(), events_tx);
        self.update_events = Some(events_rx);
        self.update_check_in_progress = true;
        self.status = "Checking for updates…".to_string();
    }

    fn start_update_download(&mut self, release: ReleaseInfo) {
        let total = release.windows_asset().map(|asset| asset.size).unwrap_or(0);
        let (events_tx, events_rx) = mpsc::channel();
        update::spawn_update_download(release.clone(), events_tx);
        self.update_dialog = UpdateDialog::Downloading {
            release,
            downloaded: 0,
            total,
        };
        self.update_events = Some(events_rx);
        self.status = "Downloading update…".to_string();
    }

    fn poll_updates(&mut self) {
        let events: Vec<UpdateEvent> = self
            .update_events
            .as_ref()
            .map(|events| events.try_iter().collect())
            .unwrap_or_default();

        for event in events {
            match event {
                UpdateEvent::CheckFinished(result) => {
                    self.update_check_in_progress = false;
                    self.update_events = None;
                    match result {
                        Ok(Some(release)) => {
                            if self.is_recording() {
                                self.pending_update = Some(release);
                                self.status = "An update is available after recording.".to_string();
                            } else {
                                self.update_dialog = UpdateDialog::Available(release);
                            }
                        }
                        Ok(None) => self.status = "Kadrin is up to date.".to_string(),
                        Err(error) => self.status = format!("Update check failed: {error}"),
                    }
                }
                UpdateEvent::DownloadProgress { downloaded, total } => {
                    if let UpdateDialog::Downloading {
                        downloaded: current_downloaded,
                        total: current_total,
                        ..
                    } = &mut self.update_dialog
                    {
                        *current_downloaded = downloaded;
                        *current_total = total;
                    }
                }
                UpdateEvent::DownloadFinished { release, result } => {
                    self.update_events = None;
                    match result {
                        Ok(path) => match update::install_update(&path) {
                            Ok(()) => std::process::exit(0),
                            Err(error) => {
                                self.update_dialog = UpdateDialog::Failed {
                                    release,
                                    message: error,
                                };
                            }
                        },
                        Err(error) => {
                            self.update_dialog = UpdateDialog::Failed {
                                release,
                                message: error,
                            };
                        }
                    }
                }
            }
        }
    }

    fn show_update_dialog(&mut self, ctx: &egui::Context) {
        let mut action = None;
        match &self.update_dialog {
            UpdateDialog::Hidden => return,
            UpdateDialog::Available(release) => {
                egui::Window::new("Update available")
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.set_width(430.0);
                        ui.heading(format!("{} is available", release.display_name()));
                        ui.label(format!("You are using v{}.", env!("CARGO_PKG_VERSION")));
                        ui.hyperlink_to("Open release page", &release.html_url);
                        if let Some(body) = release
                            .body
                            .as_deref()
                            .filter(|body| !body.trim().is_empty())
                        {
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical()
                                .max_height(150.0)
                                .show(ui, |ui| {
                                    ui.label(RichText::new(body).small().weak());
                                });
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("Update now").clicked() {
                                action = Some(UpdateAction::Download);
                            }
                            if ui.button("Later").clicked() {
                                action = Some(UpdateAction::Later);
                            }
                            if ui.button("Ignore this version").clicked() {
                                action = Some(UpdateAction::Ignore);
                            }
                        });
                    });
            }
            UpdateDialog::Downloading {
                downloaded, total, ..
            } => {
                egui::Window::new("Updating Kadrin")
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.set_width(360.0);
                        ui.label("Downloading update…");
                        let progress = if *total == 0 {
                            0.0
                        } else {
                            (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
                        };
                        ui.add(egui::ProgressBar::new(progress).show_percentage());
                        ui.label("Kadrin will restart when the update is installed.");
                    });
            }
            UpdateDialog::Failed { message, .. } => {
                egui::Window::new("Update failed")
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.set_width(380.0);
                        ui.label(RichText::new(message).color(Color32::from_rgb(255, 120, 130)));
                        ui.horizontal(|ui| {
                            if ui.button("Retry").clicked() {
                                action = Some(UpdateAction::Retry);
                            }
                            if ui.button("Close").clicked() {
                                action = Some(UpdateAction::Close);
                            }
                        });
                    });
            }
        }

        match action {
            Some(UpdateAction::Download) => {
                if let UpdateDialog::Available(release) = self.update_dialog.clone() {
                    self.start_update_download(release);
                }
            }
            Some(UpdateAction::Later) => {
                self.update_dialog = UpdateDialog::Hidden;
                self.status = "Update postponed.".to_string();
            }
            Some(UpdateAction::Ignore) => {
                if let UpdateDialog::Available(release) = self.update_dialog.clone() {
                    self.update_config.ignore_version(&release.tag_name);
                    if let Err(error) = self.update_config.save() {
                        self.error = Some(format!("Could not save update preference: {error}"));
                    }
                    self.update_dialog = UpdateDialog::Hidden;
                    self.status = format!("Ignored {}", release.tag_name);
                }
            }
            Some(UpdateAction::Retry) => {
                if let UpdateDialog::Failed { release, .. } = self.update_dialog.clone() {
                    self.start_update_download(release);
                }
            }
            Some(UpdateAction::Close) => self.update_dialog = UpdateDialog::Hidden,
            None => {}
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_recorder();
        self.poll_updates();
        if !self.is_recording() {
            if let Some(release) = self.pending_update.take() {
                self.update_dialog = UpdateDialog::Available(release);
            }
        }

        let background_enabled = self.update_dialog.is_hidden();
        let status = self.status.clone();
        let update_check_in_progress = self.update_check_in_progress;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_enabled_ui(background_enabled, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Kadrin").size(30.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).weak());
                    });
                });
                ui.label(
                    RichText::new("Simple screen recording, with your cursor in focus.").weak(),
                );
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.label("Display");
                    let selected = self
                        .monitors
                        .get(self.selected_monitor)
                        .map(|monitor| monitor.label.clone())
                        .unwrap_or_else(|| "No display".to_string());
                    egui::ComboBox::from_id_salt("display_selector")
                        .selected_text(selected)
                        .width(280.0)
                        .show_ui(ui, |ui| {
                            for (index, monitor) in self.monitors.iter().enumerate() {
                                ui.selectable_value(
                                    &mut self.selected_monitor,
                                    index,
                                    &monitor.label,
                                );
                            }
                        });
                });

                ui.horizontal(|ui| {
                    ui.label("Save to");
                    ui.label(
                        RichText::new(self.output_dir.display().to_string())
                            .color(Color32::from_rgb(170, 180, 195)),
                    );
                    if ui
                        .add_enabled(!self.is_recording(), egui::Button::new("Choose…"))
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title("Choose where Kadrin saves recordings")
                            .pick_folder()
                        {
                            self.output_dir = path;
                            self.error = None;
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("Format");
                    egui::ComboBox::from_id_salt("format_selector")
                        .selected_text(self.output_format.label())
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.output_format, VideoFormat::Mp4, "MP4");
                            ui.selectable_value(&mut self.output_format, VideoFormat::Mkv, "MKV");
                        });
                });

                ui.add_space(4.0);
                ui.add_enabled_ui(!self.is_recording(), |ui| {
                    ui.checkbox(
                        &mut self.halo_enabled,
                        "Cursor halo (included in the video)",
                    );
                });
                ui.label(
                    RichText::new("The pointer and halo are drawn into the recording itself.")
                        .small()
                        .weak(),
                );

                ui.add_space(14.0);
                if self.is_recording() {
                    let stop_requested = self.is_finalizing();
                    ui.vertical_centered(|ui| {
                        let elapsed = self
                            .stopped_at
                            .unwrap_or_else(Instant::now)
                            .duration_since(self.started_at.unwrap_or_else(Instant::now));
                        ui.label(RichText::new(format_timer(elapsed)).size(38.0).monospace());
                        if stop_requested {
                            ui.label(
                                RichText::new("Finalizing video…")
                                    .color(Color32::from_rgb(94, 234, 212)),
                            );
                        } else {
                            ui.label(format!("Recording · {} frames", self.frame_count));
                        }
                    });
                    ui.add_space(10.0);
                    ui.vertical_centered(|ui| {
                        let button = egui::Button::new(RichText::new("Stop recording").strong())
                            .min_size(egui::vec2(210.0, 40.0))
                            .fill(Color32::from_rgb(190, 55, 70));
                        if ui.add_enabled(!stop_requested, button).clicked() {
                            self.stop_recording();
                        }
                    });
                    ctx.request_repaint_after(Duration::from_millis(100));
                } else {
                    ui.vertical_centered(|ui| {
                        let button = egui::Button::new(RichText::new("Start recording").strong())
                            .min_size(egui::vec2(210.0, 40.0))
                            .fill(Color32::from_rgb(20, 125, 115));
                        if ui.add_enabled(!self.monitors.is_empty(), button).clicked() {
                            self.start_recording();
                        }
                    });
                }

                if let Some(path) = &self.last_saved {
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Last recording").strong());
                        ui.label(RichText::new(path.display().to_string()).weak());
                        if ui.button("Open folder").clicked() {
                            open_output_folder(path);
                        }
                    });
                }

                if let Some(error) = &self.error {
                    ui.add_space(8.0);
                    ui.label(RichText::new(error).color(Color32::from_rgb(255, 120, 130)));
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&status).small().weak());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("MP4 / MKV · 30 FPS · Video only")
                                .small()
                                .weak(),
                        );
                        if ui
                            .add_enabled(
                                !update_check_in_progress,
                                egui::Button::new("Check for updates"),
                            )
                            .clicked()
                        {
                            self.start_update_check();
                        }
                    });
                });
            });
        });

        self.show_update_dialog(ctx);
    }
}

impl eframe::App for KadrinApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        KadrinApp::update(self, ctx, frame);
    }
}

fn format_timer(duration: Duration) -> String {
    let total_seconds = duration.as_secs();
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    let tenths = duration.subsec_millis() / 100;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{tenths}")
}

fn open_output_folder(path: &std::path::Path) {
    let folder = path.parent().unwrap_or(path);
    let _ = std::process::Command::new("explorer").arg(folder).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_formats_hours_minutes_seconds_and_tenths() {
        let duration = Duration::from_millis(3_723_456);
        assert_eq!(format_timer(duration), "01:02:03.4");
    }
}
