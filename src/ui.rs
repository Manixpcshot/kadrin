use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, FontId, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense, Stroke,
    Vec2,
};

use crate::capture::{list_monitors, Monitor};
use crate::recorder::{spawn_recorder, RecorderEvent, RecordingSettings, VideoFormat};
use crate::update::{self, ReleaseInfo, UpdateConfig, UpdateEvent};

const BACKGROUND: Color32 = Color32::from_rgb(9, 12, 19);
const SIDEBAR_BACKGROUND: Color32 = Color32::from_rgb(12, 16, 25);
const SURFACE: Color32 = Color32::from_rgb(18, 23, 34);
const SURFACE_RAISED: Color32 = Color32::from_rgb(24, 30, 44);
const SURFACE_HOVER: Color32 = Color32::from_rgb(31, 39, 56);
const PREVIEW_BACKGROUND: Color32 = Color32::from_rgb(10, 15, 24);
const BORDER: Color32 = Color32::from_rgb(43, 52, 70);
const TEXT: Color32 = Color32::from_rgb(239, 243, 249);
const MUTED: Color32 = Color32::from_rgb(143, 155, 175);
const FAINT: Color32 = Color32::from_rgb(91, 104, 126);
const ACCENT: Color32 = Color32::from_rgb(45, 212, 191);
const ACCENT_DARK: Color32 = Color32::from_rgb(18, 93, 86);
const ACCENT_SOFT: Color32 = Color32::from_rgb(16, 43, 43);
const DANGER: Color32 = Color32::from_rgb(251, 113, 133);
const DANGER_DARK: Color32 = Color32::from_rgb(136, 44, 62);
const DANGER_SOFT: Color32 = Color32::from_rgb(55, 28, 39);
const WARNING: Color32 = Color32::from_rgb(251, 191, 36);
const SUCCESS: Color32 = Color32::from_rgb(74, 222, 128);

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

enum RecordingCardAction {
    Start,
    Stop,
}

pub fn configure_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = PREVIEW_BACKGROUND;
    visuals.override_text_color = Some(TEXT);
    visuals.widgets.noninteractive.rounding = Rounding::same(12.0);
    visuals.widgets.noninteractive.bg_fill = SURFACE_RAISED;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.inactive.rounding = Rounding::same(11.0);
    visuals.widgets.inactive.bg_fill = SURFACE_RAISED;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, MUTED);
    visuals.widgets.hovered.rounding = Rounding::same(11.0);
    visuals.widgets.hovered.bg_fill = SURFACE_HOVER;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.active.rounding = Rounding::same(11.0);
    visuals.widgets.active.bg_fill = ACCENT_DARK;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        style.spacing.button_padding = Vec2::new(15.0, 9.0);
        style.spacing.interact_size.y = 34.0;
    });
}

impl KadrinApp {
    pub fn new() -> Self {
        let monitors = list_monitors().unwrap_or_default();
        let output_dir = dirs::video_dir()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let status = if monitors.is_empty() {
            "No displays were found.".to_string()
        } else {
            "Ready to record".to_string()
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
        self.status = "Recording in progress".to_string();
    }

    fn stop_recording(&mut self) {
        if let Some(recording) = &mut self.active_recording {
            recording.stop.store(true, Ordering::Relaxed);
            recording.stop_requested = true;
            self.stopped_at = Some(Instant::now());
            self.status = "Finalizing video".to_string();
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
                    self.status = "Recording saved".to_string();
                }
                RecorderEvent::Failed(error) => {
                    self.active_recording = None;
                    self.stopped_at = Some(Instant::now());
                    self.error = Some(error);
                    self.status = "Recording failed".to_string();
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
        self.status = "Checking for updates".to_string();
    }

    fn start_update_download(&mut self, release: ReleaseInfo) {
        let total = release.windows_asset().map(|asset| asset.size).unwrap_or(0);
        let (events_tx, events_rx) = mpsc::channel();
        update::spawn_update_download(release.clone(), events_tx);
        self.update_dialog = UpdateDialog::Downloading {
            downloaded: 0,
            total,
        };
        self.update_events = Some(events_rx);
        self.status = "Downloading update".to_string();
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
                                self.status = "An update is available after recording".to_string();
                            } else {
                                self.update_dialog = UpdateDialog::Available(release);
                            }
                        }
                        Ok(None) => self.status = "Kadrin is up to date".to_string(),
                        Err(error) => self.status = format!("Update check failed: {error}"),
                    }
                }
                UpdateEvent::DownloadProgress { downloaded, total } => {
                    if let UpdateDialog::Downloading {
                        downloaded: current_downloaded,
                        total: current_total,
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

    fn show_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("kadrin_sidebar")
            .exact_width(236.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(SIDEBAR_BACKGROUND)
                    .stroke(Stroke::new(1.0_f32, BORDER)),
            )
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(2.0);
                    paint_logo(ui, 42.0);
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Kadrin").size(25.0).strong());
                        ui.label(RichText::new("Screen recorder").small().color(MUTED));
                    });
                });

                ui.add_space(26.0);
                sidebar_label(ui, "STATUS");
                let recording = self.is_recording();
                let finalizing = self.is_finalizing();
                let (status_text, status_color) = if finalizing {
                    ("Finalizing", WARNING)
                } else if recording {
                    ("Recording", DANGER)
                } else {
                    ("Ready", ACCENT)
                };
                egui::Frame::none()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::symmetric(14.0, 13.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.painter().circle_filled(
                                Pos2::new(18.0, ui.cursor().min.y + 13.0),
                                4.5,
                                status_color,
                            );
                            ui.add_space(12.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(status_text).strong());
                                ui.label(
                                    RichText::new(if recording {
                                        "Your screen is being captured"
                                    } else {
                                        "All set for your next take"
                                    })
                                    .small()
                                    .color(MUTED),
                                );
                            });
                        });
                    });

                ui.add_space(24.0);
                sidebar_label(ui, "WORKSPACE");
                sidebar_item(ui, "Record", true);
                if ui
                    .add_enabled(
                        !self.update_check_in_progress,
                        egui::Button::new("Check for updates")
                            .min_size(Vec2::new(196.0, 38.0))
                            .fill(Color32::TRANSPARENT),
                    )
                    .clicked()
                {
                    self.start_update_check();
                }

                ui.add_space(24.0);
                egui::Frame::none()
                    .fill(ACCENT_SOFT)
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(45, 212, 191, 48)))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::symmetric(14.0, 13.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new("Cursor halo").strong().color(ACCENT));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "The pointer highlight is baked into your video, not just the preview.",
                            )
                            .small()
                            .color(MUTED),
                        );
                    });

                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new(format!("Kadrin v{}", env!("CARGO_PKG_VERSION")))
                            .small()
                            .color(FAINT),
                    );
                    ui.label(RichText::new("Windows · Video only · 30 FPS").small().color(FAINT));
                });
            });
    }

    fn show_studio(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BACKGROUND)
                    .inner_margin(Margin::symmetric(24.0, 20.0)),
            )
            .show(ctx, |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Recording studio").size(29.0).strong());
                        ui.label(
                            RichText::new("A clean capture, a clear pointer, one click away.")
                                .color(MUTED),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (label, color) = if self.is_recording() {
                            ("Live", DANGER)
                        } else {
                            ("Ready", ACCENT)
                        };
                        status_pill(ui, label, color);
                    });
                });

                ui.add_space(18.0);
                let available_width = ui.available_width();
                let settings_width = 304.0;
                let preview_width = (available_width - settings_width - 14.0).max(360.0);
                let recording = self.is_recording();
                ui.horizontal_top(|ui| {
                    ui.set_width(available_width);
                    show_preview_card(ui, preview_width, self.monitors.get(self.selected_monitor));
                    ui.add_space(14.0);
                    show_settings_card(
                        ui,
                        settings_width,
                        &self.monitors,
                        &mut self.selected_monitor,
                        &mut self.output_dir,
                        &mut self.output_format,
                        &mut self.halo_enabled,
                        recording,
                        &mut self.error,
                    );
                });

                ui.add_space(14.0);
                let recording_action = show_recording_card(
                    ui,
                    recording,
                    self.is_finalizing(),
                    self.started_at,
                    self.stopped_at,
                    self.frame_count,
                    self.monitors.is_empty(),
                );
                match recording_action {
                    Some(RecordingCardAction::Start) => self.start_recording(),
                    Some(RecordingCardAction::Stop) => self.stop_recording(),
                    None => {}
                }

                if let Some(path) = &self.last_saved {
                    ui.add_space(12.0);
                    show_recent_recording(ui, path);
                }

                if let Some(error) = &self.error {
                    ui.add_space(12.0);
                    error_banner(ui, error);
                }

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.status).small().color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} · 30 FPS · Motion-JPEG",
                                self.output_format.label()
                            ))
                            .small()
                            .color(FAINT),
                        );
                    });
                });

                if self.is_recording() {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            });
    }

    fn show_update_dialog(&mut self, ctx: &egui::Context) {
        let mut action = None;
        match &self.update_dialog {
            UpdateDialog::Hidden => return,
            UpdateDialog::Available(release) => {
                update_window().show(ctx, |ui| {
                    ui.set_width(470.0);
                    ui.horizontal(|ui| {
                        update_icon(ui, ACCENT, ACCENT_SOFT);
                        ui.add_space(14.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("A fresh version is ready")
                                    .size(23.0)
                                    .strong(),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Kadrin {} is available · you are on v{}",
                                    release.tag_name,
                                    env!("CARGO_PKG_VERSION")
                                ))
                                .color(MUTED),
                            );
                        });
                    });
                    ui.add_space(16.0);
                    ui.hyperlink_to("View release notes", &release.html_url);
                    if let Some(body) = release
                        .body
                        .as_deref()
                        .filter(|body| !body.trim().is_empty())
                    {
                        ui.add_space(8.0);
                        egui::Frame::none()
                            .fill(PREVIEW_BACKGROUND)
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .rounding(Rounding::same(12.0))
                            .inner_margin(Margin::symmetric(14.0, 12.0))
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(150.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.label(RichText::new(body).small().color(MUTED));
                                    });
                            });
                    }
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Update now", true) {
                            action = Some(UpdateAction::Download);
                        }
                        if secondary_button(ui, "Later", true) {
                            action = Some(UpdateAction::Later);
                        }
                        if ghost_button(ui, "Ignore this version", true) {
                            action = Some(UpdateAction::Ignore);
                        }
                    });
                });
            }
            UpdateDialog::Downloading { downloaded, total } => {
                update_window().show(ctx, |ui| {
                    ui.set_width(390.0);
                    ui.vertical_centered(|ui| {
                        update_icon(ui, ACCENT, ACCENT_SOFT);
                        ui.add_space(14.0);
                        ui.label(RichText::new("Updating Kadrin").size(23.0).strong());
                        ui.label(RichText::new("Downloading the new version…").color(MUTED));
                        ui.add_space(16.0);
                        let progress = if *total == 0 {
                            0.0
                        } else {
                            (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
                        };
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .show_percentage()
                                .desired_height(8.0),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("Kadrin will restart when the update is installed.")
                                .small()
                                .color(FAINT),
                        );
                    });
                });
            }
            UpdateDialog::Failed { message, .. } => {
                update_window().show(ctx, |ui| {
                    ui.set_width(410.0);
                    ui.horizontal(|ui| {
                        update_icon(ui, DANGER, DANGER_SOFT);
                        ui.add_space(14.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Update could not be installed")
                                    .size(22.0)
                                    .strong(),
                            );
                            ui.label(RichText::new(message).color(DANGER));
                        });
                    });
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Try again", true) {
                            action = Some(UpdateAction::Retry);
                        }
                        if secondary_button(ui, "Close", true) {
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
                self.status = "Update postponed".to_string();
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
        self.show_sidebar(ctx);
        self.show_studio(ctx);

        if !background_enabled {
            let screen = ctx.screen_rect();
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("update_backdrop"),
            ))
            .rect_filled(screen, 0.0, Color32::from_black_alpha(145));
        }
        self.show_update_dialog(ctx);
    }
}

impl eframe::App for KadrinApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        KadrinApp::update(self, ctx, frame);
    }
}

fn update_window() -> egui::Window<'static> {
    egui::Window::new("")
        .id(egui::Id::new("kadrin_update_window"))
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .frame(
            egui::Frame::none()
                .fill(SURFACE)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .rounding(Rounding::same(20.0))
                .inner_margin(Margin::symmetric(22.0, 20.0)),
        )
}

fn show_preview_card(ui: &mut egui::Ui, width: f32, monitor: Option<&Monitor>) {
    egui::Frame::none()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(18.0))
        .inner_margin(Margin::symmetric(18.0, 16.0))
        .show(ui, |ui| {
            ui.set_width(width - 36.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Display preview").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(if monitor.is_some() {
                            "Connected"
                        } else {
                            "No display"
                        })
                        .small()
                        .color(if monitor.is_some() {
                            SUCCESS
                        } else {
                            DANGER
                        }),
                    );
                });
            });
            ui.add_space(12.0);
            let preview_height = 224.0;
            let (rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), preview_height),
                Sense::hover(),
            );
            let painter = ui.painter();
            painter.rect_filled(rect, Rounding::same(14.0), PREVIEW_BACKGROUND);
            painter.rect_stroke(
                rect,
                Rounding::same(14.0),
                Stroke::new(1.0_f32, Color32::from_rgb(31, 42, 60)),
            );

            for index in 1..8 {
                let x = rect.left() + rect.width() * index as f32 / 8.0;
                painter.line_segment(
                    [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(80, 100, 130, 16)),
                );
            }
            for index in 1..5 {
                let y = rect.top() + rect.height() * index as f32 / 5.0;
                painter.line_segment(
                    [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(80, 100, 130, 16)),
                );
            }

            let center = rect.center();
            let monitor_width = 104.0;
            let monitor_height = 64.0;
            let monitor_rect = Rect::from_center_size(
                center - Vec2::new(0.0, 12.0),
                Vec2::new(monitor_width, monitor_height),
            );
            painter.rect_filled(
                monitor_rect,
                Rounding::same(8.0),
                Color32::from_rgba_unmultiplied(45, 212, 191, 18),
            );
            painter.rect_stroke(
                monitor_rect,
                Rounding::same(8.0),
                Stroke::new(2.0_f32, ACCENT),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x, monitor_rect.bottom()),
                    Pos2::new(center.x, monitor_rect.bottom() + 13.0),
                ],
                Stroke::new(2.0_f32, ACCENT),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - 22.0, monitor_rect.bottom() + 13.0),
                    Pos2::new(center.x + 22.0, monitor_rect.bottom() + 13.0),
                ],
                Stroke::new(2.0_f32, ACCENT),
            );

            painter.circle_stroke(
                center + Vec2::new(27.0, -18.0),
                15.0,
                Stroke::new(2.0_f32, Color32::from_rgba_unmultiplied(45, 212, 191, 110)),
            );
            painter.circle_filled(center + Vec2::new(27.0, -18.0), 4.0, ACCENT);

            let label = monitor
                .map(|monitor| monitor.label.as_str())
                .unwrap_or("Connect a display to begin");
            painter.text(
                Pos2::new(center.x, rect.bottom() - 34.0),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(14.0),
                TEXT,
            );
            painter.text(
                Pos2::new(center.x, rect.bottom() - 15.0),
                Align2::CENTER_CENTER,
                "Cursor halo is included in the exported video",
                FontId::proportional(11.0),
                FAINT,
            );

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                preview_badge(ui, "30 FPS");
                preview_badge(ui, "Motion-JPEG");
                preview_badge(ui, "GPU-free");
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn show_settings_card(
    ui: &mut egui::Ui,
    width: f32,
    monitors: &[Monitor],
    selected_monitor: &mut usize,
    output_dir: &mut PathBuf,
    output_format: &mut VideoFormat,
    halo_enabled: &mut bool,
    recording: bool,
    error: &mut Option<String>,
) {
    egui::Frame::none()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(18.0))
        .inner_margin(Margin::symmetric(18.0, 16.0))
        .show(ui, |ui| {
            ui.set_width(width - 36.0);
            ui.label(RichText::new("Recording settings").size(17.0).strong());
            ui.add_space(16.0);

            ui.label(RichText::new("Display").small().color(MUTED));
            ui.add_space(6.0);
            let selected = monitors
                .get(*selected_monitor)
                .map(|monitor| monitor.label.clone())
                .unwrap_or_else(|| "No display found".to_string());
            egui::ComboBox::from_id_salt("display_selector")
                .selected_text(selected)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (index, monitor) in monitors.iter().enumerate() {
                        ui.selectable_value(selected_monitor, index, &monitor.label);
                    }
                });

            ui.add_space(14.0);
            ui.label(RichText::new("Format").small().color(MUTED));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let mp4_selected = matches!(output_format, VideoFormat::Mp4);
                let mkv_selected = matches!(output_format, VideoFormat::Mkv);
                if format_button(ui, "MP4", "Best compatibility", mp4_selected, !recording) {
                    *output_format = VideoFormat::Mp4;
                }
                if format_button(ui, "MKV", "Robust recovery", mkv_selected, !recording) {
                    *output_format = VideoFormat::Mkv;
                }
            });

            ui.add_space(14.0);
            ui.label(RichText::new("Save location").small().color(MUTED));
            ui.add_space(6.0);
            egui::Frame::none()
                .fill(PREVIEW_BACKGROUND)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .rounding(Rounding::same(11.0))
                .inner_margin(Margin::symmetric(11.0, 10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        paint_folder(ui, 18.0, MUTED);
                        ui.add_space(9.0);
                        ui.vertical(|ui| {
                            ui.add_space(1.0);
                            ui.label(
                                RichText::new(
                                    output_dir
                                        .file_name()
                                        .and_then(|name| name.to_str())
                                        .unwrap_or("Videos"),
                                )
                                .strong(),
                            );
                            ui.label(
                                RichText::new(output_dir.display().to_string())
                                    .small()
                                    .color(FAINT),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(!recording, egui::Button::new("Change"))
                                .clicked()
                            {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title("Choose where Kadrin saves recordings")
                                    .pick_folder()
                                {
                                    *output_dir = path;
                                    *error = None;
                                }
                            }
                        });
                    });
                });

            ui.add_space(14.0);
            toggle_row(
                ui,
                "Cursor halo",
                "Make the pointer easy to follow",
                halo_enabled,
                !recording,
            );

            ui.add_space(14.0);
            ui.label(
                RichText::new("Video only · 30 FPS · No FFmpeg required")
                    .small()
                    .color(FAINT),
            );
        });
}

#[allow(clippy::too_many_arguments)]
fn show_recording_card(
    ui: &mut egui::Ui,
    recording: bool,
    finalizing: bool,
    started_at: Option<Instant>,
    stopped_at: Option<Instant>,
    frame_count: usize,
    no_monitors: bool,
) -> Option<RecordingCardAction> {
    let mut action = None;
    egui::Frame::none()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(18.0))
        .inner_margin(Margin::symmetric(20.0, 16.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 40.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Capture timer").small().color(MUTED));
                    let elapsed = match (recording, started_at) {
                        (true, Some(started_at)) => stopped_at
                            .unwrap_or_else(Instant::now)
                            .duration_since(started_at),
                        _ => Duration::ZERO,
                    };
                    ui.label(
                        RichText::new(format_timer(elapsed))
                            .size(34.0)
                            .monospace()
                            .color(TEXT),
                    );
                    ui.label(
                        RichText::new(if finalizing {
                            "Writing the final container…".to_string()
                        } else if recording {
                            format!("Recording · {frame_count} frames")
                        } else {
                            "Ready when you are".to_string()
                        })
                        .small()
                        .color(if recording { DANGER } else { MUTED }),
                    );
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if recording {
                        let button = egui::Button::new(
                            RichText::new("Stop recording")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .min_size(Vec2::new(196.0, 48.0))
                        .rounding(Rounding::same(13.0))
                        .fill(if finalizing { DANGER_DARK } else { DANGER })
                        .stroke(Stroke::new(0.0_f32, Color32::TRANSPARENT));
                        if ui.add_enabled(!finalizing, button).clicked() {
                            action = Some(RecordingCardAction::Stop);
                        }
                    } else {
                        let button = egui::Button::new(
                            RichText::new("Start recording")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .min_size(Vec2::new(196.0, 48.0))
                        .rounding(Rounding::same(13.0))
                        .fill(if no_monitors { ACCENT_DARK } else { ACCENT })
                        .stroke(Stroke::new(0.0_f32, Color32::TRANSPARENT));
                        if ui.add_enabled(!no_monitors, button).clicked() {
                            action = Some(RecordingCardAction::Start);
                        }
                    }
                });
            });
        });
    action
}

fn show_recent_recording(ui: &mut egui::Ui, path: &std::path::Path) {
    egui::Frame::none()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::symmetric(16.0, 12.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.painter()
                    .circle_filled(Pos2::new(22.0, ui.cursor().min.y + 14.0), 5.0, SUCCESS);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Last recording").strong());
                    ui.label(
                        RichText::new(
                            path.file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("Recording"),
                        )
                        .small()
                        .color(MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if secondary_button(ui, "Open folder", true) {
                        open_output_folder(path);
                    }
                });
            });
        });
}

fn error_banner(ui: &mut egui::Ui, message: &str) {
    egui::Frame::none()
        .fill(DANGER_SOFT)
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(251, 113, 133, 70),
        ))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::symmetric(14.0, 11.0))
        .show(ui, |ui| {
            ui.label(RichText::new(message).color(DANGER));
        });
}

fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::none()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            24,
        ))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70),
        ))
        .rounding(Rounding::same(20.0))
        .inner_margin(Margin::symmetric(12.0, 5.0))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().strong().color(color));
        });
}

fn preview_badge(ui: &mut egui::Ui, label: &str) {
    egui::Frame::none()
        .fill(SURFACE_RAISED)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(9.0, 4.0))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().color(MUTED));
        });
}

fn format_button(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    selected: bool,
    enabled: bool,
) -> bool {
    let width = (ui.available_width() - 8.0) / 2.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 58.0), Sense::click());
    let fill = if selected {
        ACCENT_SOFT
    } else {
        PREVIEW_BACKGROUND
    };
    let stroke = if selected { ACCENT } else { BORDER };
    ui.painter().rect_filled(rect, Rounding::same(11.0), fill);
    ui.painter()
        .rect_stroke(rect, Rounding::same(11.0), Stroke::new(1.0_f32, stroke));
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.top() + 10.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(14.0),
        if selected { ACCENT } else { TEXT },
    );
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.top() + 31.0),
        Align2::LEFT_TOP,
        subtitle,
        FontId::proportional(10.0),
        MUTED,
    );
    response.clicked() && enabled
}

fn toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    value: &mut bool,
    enabled: bool,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(12.0), PREVIEW_BACKGROUND);
    painter.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, BORDER));
    painter.text(
        Pos2::new(rect.left() + 13.0, rect.top() + 9.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(14.0),
        if enabled { TEXT } else { MUTED },
    );
    painter.text(
        Pos2::new(rect.left() + 13.0, rect.top() + 30.0),
        Align2::LEFT_TOP,
        subtitle,
        FontId::proportional(10.0),
        FAINT,
    );

    let toggle = Rect::from_min_size(
        Pos2::new(rect.right() - 56.0, rect.center().y - 12.0),
        Vec2::new(42.0, 24.0),
    );
    let track = if *value {
        ACCENT
    } else {
        Color32::from_rgb(55, 65, 84)
    };
    painter.rect_filled(toggle, Rounding::same(12.0), track);
    let knob_x = if *value {
        toggle.right() - 12.0
    } else {
        toggle.left() + 12.0
    };
    painter.circle_filled(Pos2::new(knob_x, toggle.center().y), 8.0, Color32::WHITE);

    if response.clicked() && enabled {
        *value = !*value;
        true
    } else {
        false
    }
}

fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
            .min_size(Vec2::new(126.0, 40.0))
            .rounding(Rounding::same(11.0))
            .fill(ACCENT)
            .stroke(Stroke::new(0.0_f32, Color32::TRANSPARENT)),
    )
    .clicked()
}

fn secondary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(label)
            .min_size(Vec2::new(92.0, 40.0))
            .rounding(Rounding::same(11.0))
            .fill(SURFACE_RAISED)
            .stroke(Stroke::new(1.0_f32, BORDER)),
    )
    .clicked()
}

fn ghost_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).color(MUTED))
            .min_size(Vec2::new(128.0, 40.0))
            .rounding(Rounding::same(11.0))
            .fill(Color32::TRANSPARENT),
    )
    .clicked()
}

fn sidebar_label(ui: &mut egui::Ui, label: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(label).small().strong().color(FAINT));
    ui.add_space(8.0);
}

fn sidebar_item(ui: &mut egui::Ui, label: &str, selected: bool) {
    let fill = if selected {
        ACCENT_SOFT
    } else {
        Color32::TRANSPARENT
    };
    let text_color = if selected { ACCENT } else { MUTED };
    ui.add_enabled(
        false,
        egui::Button::new(RichText::new(label).strong().color(text_color))
            .min_size(Vec2::new(196.0, 40.0))
            .rounding(Rounding::same(11.0))
            .fill(fill),
    );
}

fn paint_logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(12.0), ACCENT);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "K",
        FontId::proportional(size * 0.55),
        Color32::from_rgb(6, 35, 33),
    );
}

fn paint_folder(ui: &mut egui::Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter();
    let tab = Rect::from_min_size(rect.min, Vec2::new(size * 0.46, size * 0.34));
    let body = Rect::from_min_size(
        Pos2::new(rect.min.x, rect.min.y + size * 0.2),
        Vec2::new(size, size * 0.68),
    );
    painter.rect_filled(tab, Rounding::same(2.0), color);
    painter.rect_filled(body, Rounding::same(3.0), color);
}

fn update_icon(ui: &mut egui::Ui, color: Color32, background: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::same(14.0), background);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "↑",
        FontId::proportional(27.0),
        color,
    );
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
