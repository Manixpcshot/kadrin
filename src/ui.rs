use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Color32, RichText};

use crate::capture::{list_monitors, Monitor};
use crate::recorder::{spawn_recorder, RecorderEvent, RecordingSettings};

pub struct KadrinApp {
    monitors: Vec<Monitor>,
    selected_monitor: usize,
    output_dir: PathBuf,
    halo_enabled: bool,
    active_recording: Option<ActiveRecording>,
    started_at: Option<Instant>,
    stopped_at: Option<Instant>,
    frame_count: usize,
    status: String,
    error: Option<String>,
    last_saved: Option<PathBuf>,
}

struct ActiveRecording {
    stop: Arc<AtomicBool>,
    events: Receiver<RecorderEvent>,
    stop_requested: bool,
}

impl KadrinApp {
    pub fn new() -> Self {
        let monitors = list_monitors().unwrap_or_default();
        let output_dir = dirs::video_dir().unwrap_or_else(|| {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        });
        let status = if monitors.is_empty() {
            "No displays were found.".to_string()
        } else {
            "Ready to record.".to_string()
        };

        Self {
            monitors,
            selected_monitor: 0,
            output_dir,
            halo_enabled: true,
            active_recording: None,
            started_at: None,
            stopped_at: None,
            frame_count: 0,
            status,
            error: None,
            last_saved: None,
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
            self.error = Some("The output folder does not exist. Choose another folder.".to_string());
            return;
        }

        let (events_tx, events_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        spawn_recorder(
            RecordingSettings {
                monitor,
                output_dir: self.output_dir.clone(),
                halo_enabled: self.halo_enabled,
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
            self.status = "Finalizing MP4…".to_string();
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

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_recorder();

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Kadrin").size(30.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("v0.1.0").weak());
                });
            });
            ui.label(RichText::new("Simple screen recording, with your cursor in focus.").weak());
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

            ui.add_space(4.0);
            ui.add_enabled_ui(!self.is_recording(), |ui| {
                ui.checkbox(&mut self.halo_enabled, "Cursor halo (included in the video)");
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
                        ui.label(RichText::new("Finalizing MP4…").color(Color32::from_rgb(94, 234, 212)));
                    } else {
                        ui.label(format!("Recording · {} frames", self.frame_count));
                    }
                });
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    let button = egui::Button::new(
                        RichText::new("Stop recording").strong(),
                    )
                    .min_size(egui::vec2(210.0, 40.0))
                    .fill(Color32::from_rgb(190, 55, 70));
                    if ui.add_enabled(!stop_requested, button).clicked() {
                        self.stop_recording();
                    }
                });
                ctx.request_repaint_after(Duration::from_millis(100));
            } else {
                ui.vertical_centered(|ui| {
                    let button = egui::Button::new(
                        RichText::new("Start recording").strong(),
                    )
                    .min_size(egui::vec2(210.0, 40.0))
                    .fill(Color32::from_rgb(20, 125, 115));
                    if ui
                        .add_enabled(!self.monitors.is_empty(), button)
                        .clicked()
                    {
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
                ui.label(RichText::new(&self.status).small().weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("MP4 · 30 FPS · Video only").small().weak());
                });
            });
        });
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
    let _ = std::process::Command::new("explorer")
        .arg(folder)
        .spawn();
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
