mod bsp;
mod mount;
mod material;
mod player;
mod renderer;
mod weapon;
mod vpk;

use bsp::BspMap;
use eframe::egui;
use mount::MountedFileSystem;
use player::{Player, PlayerInput};
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use vpk::VpkArchive;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Game,
}

#[derive(Clone, Copy)]
struct MenuCamera {
    origin: [f32; 3],
    pitch: f32,
    yaw: f32,
}

struct SplashVideo {
    frames: Receiver<Vec<u8>>,
    texture: Option<egui::TextureHandle>,
    disconnected: bool,
}

impl SplashVideo {
    fn start() -> Option<Self> {
        let video_path = resolve_media_file("src/media/valve.bik")
            .or_else(|| resolve_media_file("media/valve.bik"))?;
        let ffmpeg = find_executable("ffmpeg")?;
        let (sender, frames) = mpsc::sync_channel::<Vec<u8>>(2);
        let mut child = Command::new(ffmpeg)
            .arg("-hide_banner")
            .arg("-loglevel").arg("error")
            .arg("-re")
            .arg("-i").arg(video_path)
            .arg("-vf").arg("scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2")
            .arg("-an").arg("-sn")
            .arg("-f").arg("rawvideo")
            .arg("-pix_fmt").arg("rgba")
            .arg("-vsync").arg("0")
            .arg("pipe:1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdout = child.stdout.take()?;
        thread::Builder::new()
            .name("source-valve-intro".to_owned())
            .spawn(move || {
                const FRAME_BYTES: usize = 1280 * 720 * 4;
                loop {
                    let mut frame = vec![0u8; FRAME_BYTES];
                    if stdout.read_exact(&mut frame).is_err() {
                        break;
                    }
                    if sender.send(frame).is_err() {
                        break;
                    }
                }
                let _ = child.wait();
            })
            .ok()?;
        Some(Self { frames, texture: None, disconnected: false })
    }

    fn update(&mut self, ctx: &egui::Context) -> bool {
        let mut latest_frame = None;
        loop {
            match self.frames.try_recv() {
                Ok(frame) => latest_frame = Some(frame),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.disconnected = true;
                    break;
                }
            }
        }
        if let Some(frame) = latest_frame {
            let image = egui::ColorImage::from_rgba_unmultiplied([1280, 720], &frame);
            if let Some(texture) = self.texture.as_mut() {
                texture.set(image, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture("valve_intro_video", image, egui::TextureOptions::LINEAR));
            }
        }
        if !self.disconnected {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        self.disconnected
    }
}

struct SourceMountApp {
    page: Page,
    selected_files: Vec<PathBuf>,
    selected_index: Option<usize>,
    filesystem: MountedFileSystem,
    virtual_path: String,
    virtual_map_path: String,
    preview: String,
    status: String,
    mount_report: String,
    loaded_map: Option<BspMap>,
    render_scene: Option<Arc<renderer::SceneData>>,
    render_error: Option<String>,
    loaded_map_source: String,
    map_error: Option<String>,
    player: Option<Player>,
    mouse_captured: bool,
    game_paused: bool,
    maps_folder: Option<PathBuf>,
    folder_maps: Vec<PathBuf>,
    settings_open: bool,
    settings_tab: usize,
    settings_window_generation: u64,
    map_dialog_open: bool,
    map_dialog_title: String,
    map_dialog_generation: u64,
    invert_mouse: bool,
    menu_background_scene: Option<Arc<renderer::SceneData>>,
    menu_background_camera: Option<MenuCamera>,
    menu_background_name: String,
    menu_camera_elapsed: f32,
    menu_video: Option<SplashVideo>,
    selected_weapon: String,
    weapon_system: weapon::WeaponSystem,
    /// Smoothed view direction for CBaseViewModel::CalcViewModelLag.
    viewmodel_last_facing: Option<[f32; 3]>,
}

impl Default for SourceMountApp {
    fn default() -> Self {
        let menu_video = SplashVideo::start();
        let mut app = Self {
            page: Page::Home,
            selected_files: load_saved_paths(),
            selected_index: None,
            filesystem: MountedFileSystem::default(),
            virtual_path: String::new(),
            virtual_map_path: "maps/".to_owned(),
            preview: String::new(),
            status: "Файловая система не подключена".to_owned(),
            mount_report: String::new(),
            loaded_map: None,
            render_scene: None,
            render_error: None,
            loaded_map_source: String::new(),
            map_error: None,
            player: None,
            mouse_captured: false,
            game_paused: false,
            maps_folder: load_maps_folder(),
            folder_maps: Vec::new(),
            settings_open: false,
            settings_tab: 0,
            settings_window_generation: 0,
            map_dialog_open: false,
            map_dialog_title: "НОВАЯ ИГРА".to_owned(),
            map_dialog_generation: 0,
            invert_mouse: load_mouse_invert(),
            menu_background_scene: None,
            menu_background_camera: None,
            menu_background_name: String::new(),
            menu_camera_elapsed: 0.0,
            menu_video,
            selected_weapon: "crowbar".to_owned(),
            weapon_system: weapon::WeaponSystem::default(),
            viewmodel_last_facing: None,
        };
        if let Ok(current_dir) = env::current_dir() {
            app.filesystem.add_root(current_dir.clone());
            app.filesystem.add_root(current_dir.join("src"));
        }
        if let Ok(executable) = env::current_exe() {
            if let Some(parent) = executable.parent() {
                app.filesystem.add_root(parent.to_path_buf());
                app.filesystem.add_root(parent.join("src"));
                if let Some(project_root) = parent.parent() {
                    app.filesystem.add_root(project_root.to_path_buf());
                    app.filesystem.add_root(project_root.join("src"));
                }
            }
        }
        if let Some(folder) = app.maps_folder.clone() {
            app.folder_maps = find_bsp_files(&folder, 8);
            if let Some(root) = folder.parent() { app.filesystem.add_root(root.to_path_buf()); }
        }

        if !app.selected_files.is_empty() {
            app.mount_all();
            app.status = format!(
                "Восстановлено архивов: {}. Подключено: {}",
                app.selected_files.len(),
                app.filesystem.archive_count()
            );
        }
        app.load_menu_background();

        app
    }
}

impl SourceMountApp {
    fn add_files(&mut self, paths: Vec<PathBuf>) {
        let mut added = 0usize;
        let mut skipped_chunks = 0usize;

        for path in paths {
            if !path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("vpk"))
            {
                continue;
            }

            if is_numbered_chunk(&path) {
                skipped_chunks += 1;
                continue;
            }

            let candidate = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            let exists = self.selected_files.iter().any(|current| {
                let current = std::fs::canonicalize(current).unwrap_or_else(|_| current.clone());
                current == candidate
            });

            if !exists {
                self.selected_files.insert(0, path);
                added += 1;
            }
        }

        let mut message = format!("Добавлено архивов: {added}");
        if skipped_chunks > 0 {
            message.push_str(&format!(". Нумерованные части пропущены: {skipped_chunks}. Они подключаются автоматически."));
        }
        if added > 0 {
            if let Err(error) = self.save_path_list() {
                message.push_str(&format!(". Не удалось сохранить список: {error}"));
            }
        }
        self.status = message;
    }

    fn pick_files(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .set_title("Выбери VPK-архивы Source")
            .add_filter("VPK archives", &["vpk"])
            .pick_files()
        {
            self.add_files(paths);
        }
    }

    fn pick_vpk_folder(&mut self) {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Выбери папку игры или каталог с VPK")
            .pick_folder()
        {
            self.import_vpk_folder(folder);
        }
    }

    fn import_vpk_folder(&mut self, folder: PathBuf) {
        let files = find_vpk_files(&folder, 14);
        let found = files.len();
        self.add_files(files);
        self.mount_all();
        self.status = format!(
            "Импорт из {}. Найдено VPK: {}. Подключено: {}",
            folder.display(),
            found,
            self.filesystem.archive_count()
        );
    }

    fn auto_import_steam(&mut self) {
        let libraries = find_steam_libraries();
        if libraries.is_empty() {
            self.status = "Папки Steam не найдены. Укажи каталог игры через «Импорт папки».".to_owned();
            return;
        }

        let mut files = Vec::new();
        for library in &libraries {
            let common = library.join("steamapps").join("common");
            if common.is_dir() {
                files.extend(find_vpk_files(&common, 14));
            }
        }
        files.sort();
        files.dedup_by(|left, right| same_path(left, right));

        let found = files.len();
        self.add_files(files);
        self.mount_all();
        self.status = format!(
            "Автоимпорт Steam завершён. Библиотек: {}. Найдено VPK: {}. Подключено: {}",
            libraries.len(),
            found,
            self.filesystem.archive_count()
        );
    }

    fn save_path_list(&self) -> Result<(), String> {
        let path = settings_file_path().ok_or_else(|| "не найдена папка настроек".to_owned())?;
        let parent = path.parent().ok_or_else(|| "не найдена папка настроек".to_owned())?;
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let contents = self
            .selected_files
            .iter()
            .map(|path| path.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(path, contents).map_err(|error| error.to_string())
    }

    fn pick_maps_folder(&mut self) {
        if let Some(folder) = rfd::FileDialog::new().set_title("Выбери папку maps").pick_folder() {
            self.maps_folder = Some(folder.clone());
            self.folder_maps = find_bsp_files(&folder, 12);
            if let Some(root) = folder.parent() { self.filesystem.add_root(root.to_path_buf()); }
            self.load_menu_background();
            if let Err(error) = save_maps_folder(&folder) { self.status = format!("Не удалось сохранить папку карт: {error}"); }
            else { self.status = format!("Папка карт: {}. Найдено BSP: {}", folder.display(), self.folder_maps.len()); }
        }
    }

    fn open_settings(&mut self) {
        self.settings_open = true;
        self.settings_window_generation = self.settings_window_generation.wrapping_add(1);
    }

    fn open_map_dialog(&mut self, title: &str) {
        self.map_dialog_title = title.to_owned();
        self.map_dialog_open = true;
        self.map_dialog_generation = self.map_dialog_generation.wrapping_add(1);
        if let Some(folder) = self.maps_folder.clone() {
            self.folder_maps = find_bsp_files(&folder, 12);
        }
    }

    fn show_modal_backdrop(&self, ctx: &egui::Context) {
        if !self.settings_open && !self.map_dialog_open { return; }
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::new("source_menu_modal_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(rect, 0.0, egui::Color32::from_black_alpha(105));
            });
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        let size = egui::vec2(560.0, 390.0);
        let center = ctx.content_rect().center();
        let position = center - size * 0.5;
        egui::Window::new("НАСТРОЙКИ")
            .id(egui::Id::new(("source_settings_window", self.settings_window_generation)))
            .open(&mut open)
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(true)
            .default_size(size)
            .default_pos(position)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (index, label) in ["Игра", "Клавиатура", "Мышь", "Геймпад", "Аудио", "Видео", "Дополнительно"].iter().enumerate() {
                        if ui.selectable_label(self.settings_tab == index, *label).clicked() {
                            self.settings_tab = index;
                        }
                    }
                });
                ui.separator();
                ui.add_space(6.0);
                match self.settings_tab {
                    0 => {
                        ui.heading("Параметры игры");
                        ui.label("WASD: движение. Shift: бег. Ctrl: присесть. Space: прыжок. Esc: пауза.");
                    }
                    1 => {
                        ui.heading("Клавиатура");
                        ui.label("W / A / S / D    Движение");
                        ui.label("Space               Прыжок");
                        ui.label("Shift                 Бег");
                        ui.label("Ctrl                   Присесть");
                        ui.label("Esc                    Пауза");
                    }
                    2 => {
                        ui.heading("Мышь");
                        let changed = ui.checkbox(&mut self.invert_mouse, "Инверсия мыши по вертикали").changed();
                        ui.label("Включи параметр, чтобы движение мыши вверх опускало взгляд, а движение вниз поднимало его.");
                        if changed {
                            if let Err(error) = save_mouse_invert(self.invert_mouse) {
                                self.status = format!("Не удалось сохранить инверсию мыши: {error}");
                            }
                        }
                    }
                    3 => {
                        ui.heading("Геймпад");
                        ui.label("Поддержка ввода геймпада пока не подключена.");
                    }
                    4 => {
                        ui.heading("Аудио");
                        ui.label("Звуковой движок пока не подключён.");
                    }
                    5 => {
                        ui.heading("Видео");
                        ui.label("Рендерер использует разрешение окна. Полноэкранный режим доступен через системное меню окна.");
                    }
                    _ => {
                        ui.heading("Дополнительно");
                        ui.label("Папка карт и пути VPK сохраняются между запусками.");
                        ui.horizontal(|ui| {
                            if ui.button("Импортировать VPK...").clicked() { self.pick_files(); }
                            if ui.button("Импортировать папку игры...").clicked() { self.pick_vpk_folder(); }
                        });
                        if ui.button("Автоматически найти VPK в Steam").clicked() { self.auto_import_steam(); }
                        ui.label(format!("Подключено архивов: {}", self.filesystem.archive_count()));
                    }
                }
            });
        self.settings_open = open;
    }

    fn show_map_dialog(&mut self, ctx: &egui::Context) {
        if !self.map_dialog_open { return; }
        let mut open = self.map_dialog_open;
        let size = egui::vec2(690.0, 540.0);
        let position = ctx.content_rect().center() - size * 0.5;
        let mut load_from_folder: Option<PathBuf> = None;
        let mut load_virtual: Option<String> = None;
        let mut start_game = false;
        egui::Window::new(self.map_dialog_title.clone())
            .id(egui::Id::new(("source_map_dialog", self.map_dialog_generation)))
            .open(&mut open)
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(true)
            .default_size(size)
            .default_pos(position)
            .show(ctx, |ui| {
                ui.label("Выбери карту для запуска.");
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Выбрать папку maps...").clicked() { self.pick_maps_folder(); }
                    if ui.button("Открыть BSP...").clicked() { self.pick_bsp(); }
                    if ui.button("Обновить список").clicked() {
                        if let Some(folder) = self.maps_folder.clone() {
                            self.folder_maps = find_bsp_files(&folder, 12);
                        }
                    }
                });
                if let Some(folder) = &self.maps_folder {
                    ui.label(egui::RichText::new(format!("Папка: {}", folder.display())).small().color(egui::Color32::GRAY));
                }
                ui.separator();
                ui.columns(2, |columns| {
                    columns[0].heading("Карты на диске");
                    egui::ScrollArea::vertical().id_salt("local_map_list").max_height(280.0).show(&mut columns[0], |ui| {
                        if self.folder_maps.is_empty() {
                            ui.weak("Выбери папку maps, чтобы увидеть BSP-файлы.");
                        }
                        for path in &self.folder_maps {
                            let label = path.file_stem().and_then(|v| v.to_str()).unwrap_or("map");
                            if ui.selectable_label(false, label).clicked() {
                                load_from_folder = Some(path.clone());
                            }
                        }
                    });
                    columns[1].heading("Карты из VPK");
                    let maps = self.filesystem.list_files_with_extension("bsp");
                    egui::ScrollArea::vertical().id_salt("vpk_map_list").max_height(280.0).show(&mut columns[1], |ui| {
                        if maps.is_empty() { ui.weak("В подключённых VPK BSP не найдены."); }
                        for path in &maps {
                            let label = path.rsplit('/').next().unwrap_or(path);
                            if ui.selectable_label(false, label).clicked() {
                                load_virtual = Some(path.clone());
                            }
                        }
                    });
                });
                ui.separator();
                if let Some(map) = self.loaded_map.as_ref() {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Выбрана карта:").strong());
                        ui.label(map_display_name(&self.loaded_map_source));
                    });
                    ui.label(egui::RichText::new(&self.loaded_map_source).small().color(egui::Color32::GRAY));
                    ui.label(format!("Треугольников: {}    Коллизионных brush-объёмов: {}", map.statistics.triangle_count, map.statistics.collision_brush_count));
                    start_game = ui.add_sized([ui.available_width(), 34.0], egui::Button::new(egui::RichText::new("НАЧАТЬ ИГРУ").strong())).clicked();
                } else {
                    ui.weak("Выбери BSP-файл из списка выше.");
                }
                if let Some(error) = &self.map_error {
                    ui.colored_label(egui::Color32::from_rgb(220, 130, 120), error);
                }
            });
        self.map_dialog_open = open;
        if let Some(path) = load_from_folder { self.load_bsp_file(path); }
        if let Some(path) = load_virtual {
            self.virtual_map_path = path.clone();
            self.load_bsp_virtual(&path);
        }
        if start_game { self.start_game(ctx); }
    }

    fn pick_bsp(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Открыть карту Source")
            .add_filter("Source BSP maps", &["bsp"])
            .pick_file()
        {
            self.load_bsp_file(path);
        }
    }

    fn remove_selected(&mut self) {
        if let Some(index) = self.selected_index {
            if index < self.selected_files.len() {
                self.selected_files.remove(index);
                self.selected_index = None;
                self.status = "Архив удалён из списка".to_owned();
                if let Err(error) = self.save_path_list() {
                    self.status.push_str(&format!(". Ошибка сохранения: {error}"));
                }
            }
        }
    }

    fn move_selected(&mut self, direction: isize) {
        let Some(index) = self.selected_index else {
            return;
        };
        let target = index as isize + direction;
        if target < 0 || target >= self.selected_files.len() as isize {
            return;
        }
        self.selected_files.swap(index, target as usize);
        self.selected_index = Some(target as usize);
        if let Err(error) = self.save_path_list() {
            self.status = format!("Не удалось сохранить порядок архивов: {error}");
        }
    }

    fn mount_all(&mut self) {
        let mut archives = Vec::new();
        let mut messages = Vec::new();

        for path in &self.selected_files {
            match VpkArchive::open(path.clone()) {
                Ok(archive) => {
                    messages.push(format!(
                        "Подключён: {} ({} файлов)",
                        path.display(),
                        archive.file_count()
                    ));
                    archives.push(archive);
                }
                Err(error) => messages.push(format!("Ошибка: {}. {error}", path.display())),
            }
        }

        let count = archives.len();
        self.filesystem = MountedFileSystem::new(archives);
        if let Ok(current_dir) = env::current_dir() {
            self.filesystem.add_root(current_dir.clone());
            self.filesystem.add_root(current_dir.join("src"));
        }
        if let Ok(executable) = env::current_exe() {
            if let Some(parent) = executable.parent() {
                self.filesystem.add_root(parent.to_path_buf());
                self.filesystem.add_root(parent.join("src"));
                if let Some(project_root) = parent.parent() {
                    self.filesystem.add_root(project_root.to_path_buf());
                    self.filesystem.add_root(project_root.join("src"));
                }
            }
        }
        for path in &self.selected_files {
            if let Some(root) = path.parent() { self.filesystem.add_root(root.to_path_buf()); }
        }
        if let Some(folder) = &self.maps_folder {
            if let Some(root) = folder.parent() { self.filesystem.add_root(root.to_path_buf()); }
        }
        self.preview.clear();
        self.mount_report = if messages.is_empty() {
            "Список архивов пуст".to_owned()
        } else {
            messages.join("\n")
        };
        self.status = format!("Подключено архивов: {count}");
        self.load_menu_background();
    }

    fn clear_archives(&mut self) {
        self.selected_files.clear();
        self.selected_index = None;
        self.filesystem = MountedFileSystem::default();
        self.mount_report.clear();
        self.preview.clear();
        self.status = "Список архивов очищен".to_owned();
        self.load_menu_background();
        if let Err(error) = self.save_path_list() {
            self.status.push_str(&format!(". Ошибка сохранения: {error}"));
        }
    }

    fn read_virtual_file(&mut self) {
        let path = self.virtual_path.trim().to_owned();
        if path.is_empty() {
            self.preview = "Укажи виртуальный путь, например materials/console/blue.vtf".to_owned();
            return;
        }

        match self.filesystem.read_file(&path) {
            Ok(bytes) => {
                let sample_len = bytes.len().min(2048);
                let sample = &bytes[..sample_len];
                let preview = if sample.contains(&0) {
                    sample
                        .iter()
                        .take(128)
                        .map(|byte| format!("{byte:02X}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    String::from_utf8_lossy(sample).into_owned()
                };
                let suffix = if bytes.len() > sample_len { "\n..." } else { "" };
                self.preview = format!("Найдено. Размер: {} байт\n\n{}{}", bytes.len(), preview, suffix);
                self.status = format!("Файл прочитан: {}", path);
            }
            Err(error) => {
                self.preview = error;
                self.status = "Файл не найден".to_owned();
            }
        }
    }

    fn load_bsp_file(&mut self, path: PathBuf) {
        let source = path.display().to_string();
        match std::fs::read(&path) {
            Ok(bytes) => self.parse_loaded_bsp(source, bytes),
            Err(error) => {
                self.loaded_map = None;
                self.render_scene = None;
                self.loaded_map_source = source;
                self.map_error = Some(format!("Не удалось прочитать BSP: {error}"));
                self.status = "Ошибка загрузки карты".to_owned();
            }
        }
    }

    fn load_bsp_virtual(&mut self, virtual_path: &str) {
        let source = virtual_path.to_owned();
        match self.filesystem.read_file(virtual_path) {
            Ok(bytes) => self.parse_loaded_bsp(source, bytes),
            Err(error) => {
                self.loaded_map = None;
                self.render_scene = None;
                self.loaded_map_source = source;
                self.map_error = Some(error);
                self.status = "Карта не найдена в VPK".to_owned();
            }
        }
    }

    fn parse_loaded_bsp(&mut self, source: String, bytes: Vec<u8>) {
        match BspMap::parse(&bytes) {
            Ok(map) => {
                let version = map.version;
                let triangles = map.statistics.triangle_count;
                let render_scene = Arc::new(renderer::build_scene(&map, &self.filesystem));
                let missing_textures = render_scene.missing_textures;
                let loaded_models = render_scene.loaded_model_instances;
                let loaded_viewmodels = render_scene.viewmodels.len();
                let animation_catalog = render_scene.viewmodels.iter()
                    .map(|(name, model)| (name.clone(), model.sequence_durations.clone()))
                    .collect();
                self.weapon_system.set_animation_catalog(animation_catalog);
                self.render_scene = Some(render_scene);
                self.loaded_map = Some(map);
                self.loaded_map_source = source.clone();
                self.map_error = None;
                self.render_error = None;
                self.status = format!("Карта загружена: {source}. BSP v{version}, треугольников: {triangles}, моделей карты: {loaded_models}, viewmodel: {loaded_viewmodels}, текстур не найдено: {missing_textures}");
            }
            Err(error) => {
                self.loaded_map = None;
                self.render_scene = None;
                self.loaded_map_source = source;
                self.map_error = Some(error.clone());
                self.status = format!("Ошибка BSP: {error}");
            }
        }
    }

    fn start_game(&mut self, ctx: &egui::Context) {
        let Some(map) = self.loaded_map.as_ref() else {
            self.status = "Сначала загрузи BSP-карту".to_owned();
            return;
        };
        match Player::spawn(map) {
            Ok(mut player) => {
                player.position[2] += 1.0;
                self.player = Some(player);
                self.selected_weapon = "crowbar".to_owned();
                self.weapon_system = weapon::WeaponSystem::default();
                self.viewmodel_last_facing = None;
                if let Some(scene) = self.render_scene.as_ref() {
                    let animation_catalog = scene.viewmodels.iter()
                        .map(|(name, model)| (name.clone(), model.sequence_durations.clone()))
                        .collect();
                    self.weapon_system.set_animation_catalog(animation_catalog);
                }
                self.map_dialog_open = false;
                self.settings_open = false;
                self.game_paused = false;
                self.mouse_captured = false;
                self.page = Page::Game;
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
                self.status = "Игрок создан на точке старта".to_owned();
            }
            Err(error) => {
                self.status = error.clone();
                self.map_error = Some(error);
            }
        }
    }

    fn release_mouse(&mut self, ctx: &egui::Context) {
        self.mouse_captured = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
    }

    fn show_game(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut game_rect = None;
        let mut game_painter = None;
        let mut capture_clicked = false;
        let escape_pressed = ctx.input(|input| input.key_pressed(egui::Key::Escape));

        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let available = ui.available_size_before_wrap();
            let size = egui::vec2(available.x.max(100.0), available.y.max(100.0));
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
            game_rect = Some(rect);
            game_painter = Some(ui.painter_at(rect));
            capture_clicked = response.clicked();
        });

        if escape_pressed && self.mouse_captured {
            self.game_paused = true;
            self.release_mouse(&ctx);
        }
        if capture_clicked && !self.game_paused {
            self.mouse_captured = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::Locked));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(false));
        }

        let requested_weapon = ctx.input(|input| {
            if input.key_pressed(egui::Key::Num1) { Some("crowbar") }
            else if input.key_pressed(egui::Key::Num2) { Some("pistol") }
            else if input.key_pressed(egui::Key::Num3) { Some("357") }
            else if input.key_pressed(egui::Key::Num4) { Some("smg1") }
            else if input.key_pressed(egui::Key::Num5) { Some("ar2") }
            else if input.key_pressed(egui::Key::Num6) { Some("shotgun") }
            else if input.key_pressed(egui::Key::Num7) { Some("crossbow") }
            else if input.key_pressed(egui::Key::Num8) { Some("rpg") }
            else if input.key_pressed(egui::Key::Num9) { Some("grenade") }
            else if input.key_pressed(egui::Key::Num0) { Some("physcannon") }
            else if input.key_pressed(egui::Key::F1) { Some("crowbar") }
            else if input.key_pressed(egui::Key::F2) { Some("bugbait") }
            else if input.key_pressed(egui::Key::F3) { Some("ar3") }
            else if input.key_pressed(egui::Key::F4) { Some("gauss") }
            else if input.key_pressed(egui::Key::F5) { Some("stunbaton") }
            else if input.key_pressed(egui::Key::F6) { Some("stunstick") }
            else if input.key_pressed(egui::Key::F7) { Some("superphyscannon") }
            else { None }
        });
        if let Some(weapon) = requested_weapon {
            let weapon = if weapon == "hands" { "crowbar" } else { weapon };
            self.weapon_system.deploy(weapon);
            self.selected_weapon = weapon.to_owned();
        }

        if let (Some(rect), Some(painter), Some(map), Some(player)) = (
            game_rect,
            game_painter,
            self.loaded_map.as_ref(),
            self.player.as_mut(),
        ) {
            if self.mouse_captured && !self.game_paused {
                let (input, mouse_delta, dt) = ctx.input(|state| {
                    let mut movement = PlayerInput::default();
                    movement.forward = state.key_down(egui::Key::W) as u8 as f32 - state.key_down(egui::Key::S) as u8 as f32;
                    movement.side = state.key_down(egui::Key::D) as u8 as f32 - state.key_down(egui::Key::A) as u8 as f32;
                    movement.jump_pressed = state.key_pressed(egui::Key::Space);
                    movement.duck = state.modifiers.ctrl;
                    movement.sprint = state.modifiers.shift;
                    movement.walk = state.modifiers.alt;
                    let relative_mouse = state.raw.events.iter().filter_map(|event| {
                        if let egui::Event::MouseMoved(delta) = event { Some(*delta) } else { None }
                    }).fold(egui::Vec2::ZERO, |total, delta| total + delta);
                    let delta = if relative_mouse.length_sq() > 0.0 { relative_mouse } else { state.pointer.delta() };
                    (movement, [delta.x, delta.y], state.stable_dt.clamp(0.0, 0.05))
                });
                let adjusted_mouse_delta = [
                    mouse_delta[0],
                    if self.invert_mouse { -mouse_delta[1] } else { mouse_delta[1] },
                ];
                player.update(map, input, adjusted_mouse_delta, dt);
                let (fire_pressed, fire_down, secondary_pressed, secondary_down, reload_pressed, inspect_pressed, inspect_alt_pressed, aim_pressed, lower_pressed) = ctx.input(|state| (
                    state.pointer.button_pressed(egui::PointerButton::Primary),
                    state.pointer.button_down(egui::PointerButton::Primary),
                    state.pointer.button_pressed(egui::PointerButton::Secondary),
                    state.pointer.button_down(egui::PointerButton::Secondary),
                    state.key_pressed(egui::Key::R),
                    state.key_pressed(egui::Key::T),
                    state.key_pressed(egui::Key::Y),
                    state.key_pressed(egui::Key::V),
                    state.key_pressed(egui::Key::X),
                ));
                let movement_speed = (player.velocity[0] * player.velocity[0] + player.velocity[1] * player.velocity[1]).sqrt();
                self.weapon_system.update_with_input(
                    dt,
                    fire_pressed,
                    fire_down,
                    secondary_pressed,
                    secondary_down,
                    reload_pressed,
                    inspect_pressed,
                    inspect_alt_pressed,
                    aim_pressed,
                    lower_pressed,
                    movement_speed,
                    adjusted_mouse_delta,
                    weapon::WeaponMovement {
                        walk: input.forward != 0.0 || input.side != 0.0,
                        sprint: input.sprint,
                        duck: player.ducked,
                    },
                );
                ctx.request_repaint();
            }

            painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(12, 16, 22));
            if let Some(scene) = self.render_scene.clone() {
                let mut camera = renderer::camera_from_player(player, rect);
                // CBaseViewModel::CalcViewModelView anchors the viewmodel at the eye;
                // CalcViewModelLag adds the pitch shift and the trailing term, and the
                // viewmodel renders at Source's dedicated viewmodel FOV.
                let frame_time = ctx.input(|state| state.stable_dt.clamp(0.0, 0.05));
                let (lag, facing) = renderer::viewmodel_lag_step(
                    &camera,
                    self.viewmodel_last_facing,
                    frame_time,
                );
                self.viewmodel_last_facing = Some(facing);
                let mut viewmodel_offset = self.weapon_system.view_model.render_offset();
                viewmodel_offset[0] += lag[0];
                viewmodel_offset[1] += lag[1];
                viewmodel_offset[2] += lag[2];
                camera.viewmodel_offset =
                    renderer::viewmodel_offset_with_lag(viewmodel_offset, player.pitch);
                let animation = self.weapon_system.view_model.render_state();
                let viewmodel = if scene.viewmodels.contains_key(&self.weapon_system.view_model.model) {
                    self.weapon_system.view_model.model.clone()
                } else if scene.viewmodels.contains_key("hands") {
                    "hands".to_owned()
                } else {
                    String::new()
                };
                painter.add(eframe::egui_wgpu::Callback::new_paint_callback(
                    rect,
                    renderer::SceneCallback { scene, camera, viewmodel, animation },
                ));
            } else {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    self.render_error.as_deref().unwrap_or("GPU-сцена не подготовлена"),
                    egui::FontId::proportional(16.0),
                    egui::Color32::WHITE,
                );
            }

            if self.mouse_captured && !self.game_paused {
                painter.line_segment(
                    [rect.center() - egui::vec2(7.0, 0.0), rect.center() + egui::vec2(7.0, 0.0)],
                    egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                );
                painter.line_segment(
                    [rect.center() - egui::vec2(0.0, 7.0), rect.center() + egui::vec2(0.0, 7.0)],
                    egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                );
                painter.text(
                    rect.left_top() + egui::vec2(14.0, 12.0),
                    egui::Align2::LEFT_TOP,
                    format!("X {:.1}  Y {:.1}  Z {:.1}
Скорость {:.0} u/s
Оружие: {}  Патроны: {}  [1-0, F1-F7, ЛКМ/ПКМ, R, T/Y, V, X]
Модель: {}
Коллизии: {}",
                        player.position[0], player.position[1], player.position[2],
                        (player.velocity[0] * player.velocity[0] + player.velocity[1] * player.velocity[1]).sqrt(),
                        self.weapon_system.active_name(), self.weapon_system.ammo_text(),
                        self.render_scene.as_ref().map(|scene| if scene.viewmodels.contains_key(&self.weapon_system.view_model.model) { "загружена" } else { "нет, показаны руки" }).unwrap_or("нет"),
                        map.statistics.collision_brush_count),
                    egui::FontId::monospace(12.0),
                    egui::Color32::from_rgb(225, 235, 242),
                );
            } else if !self.game_paused {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "ЩЁЛКНИ, ЧТОБЫ НАЧАТЬ ИГРУ",
                    egui::FontId::proportional(19.0),
                    egui::Color32::from_rgb(225, 235, 242),
                );
                painter.text(
                    rect.center() + egui::vec2(0.0, 30.0),
                    egui::Align2::CENTER_CENTER,
                    "WASD  движение    Space  прыжок    Ctrl  присесть    Shift  бег    Esc  пауза",
                    egui::FontId::proportional(12.0),
                    egui::Color32::from_rgb(145, 165, 180),
                );
            }
        }

        if self.game_paused {
            egui::Area::new(egui::Id::new("game_pause_overlay"))
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    egui::Frame::window(ui.style()).show(ui, |ui| {
                        ui.set_min_width(300.0);
                        ui.heading("Пауза");
                        ui.label("Игра приостановлена.");
                        ui.add_space(8.0);
                        if ui.button("Продолжить").clicked() {
                            self.game_paused = false;
                            self.mouse_captured = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::Locked));
                            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(false));
                        }
                        if ui.button("Главное меню").clicked() {
                            self.release_mouse(&ctx);
                            self.player = None;
                            self.game_paused = false;
                            self.page = Page::Home;
                        }
                    });
                });
        }
    }

    fn load_menu_background(&mut self) {
        self.menu_background_scene = None;
        self.menu_background_camera = None;
        self.menu_background_name.clear();

        let mut local_candidates = self.folder_maps.iter()
            .filter(|path| path.file_stem().and_then(|value| value.to_str())
                .is_some_and(|name| name.to_ascii_lowercase().contains("background")))
            .cloned()
            .collect::<Vec<_>>();
        local_candidates.sort_by_key(|path| path.file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new(""))
            .to_string_lossy().to_ascii_lowercase());

        let mut candidates: Vec<(String, Option<PathBuf>)> = local_candidates.into_iter()
            .map(|path| (path.display().to_string(), Some(path)))
            .collect();
        let mut virtual_candidates = self.filesystem.list_files_with_extension("bsp")
            .into_iter()
            .filter(|path| Path::new(path).file_stem().and_then(|value| value.to_str())
                .is_some_and(|name| name.to_ascii_lowercase().contains("background")))
            .collect::<Vec<_>>();
        virtual_candidates.sort_by_key(|path| path.to_ascii_lowercase());
        for path in virtual_candidates {
            if !candidates.iter().any(|(name, _)| name.eq_ignore_ascii_case(&path)) {
                candidates.push((path, None));
            }
        }

        let had_candidates = !candidates.is_empty();
        for (source, local_path) in candidates {
            let bytes = match local_path {
                Some(path) => fs::read(path).ok(),
                None => self.filesystem.read_file(&source).ok(),
            };
            let Some(bytes) = bytes else { continue; };
            let Ok(map) = BspMap::parse(&bytes) else { continue; };
            let camera = menu_camera_from_map(&map);
            let scene = renderer::build_scene(&map, &self.filesystem);
            self.menu_background_scene = Some(Arc::new(scene));
            self.menu_background_camera = Some(camera);
            self.menu_background_name = source;
            return;
        }
        if had_candidates {
            self.status = "Фоновые BSP найдены, но не удалось разобрать ни одну карту.".to_owned();
        } else {
            self.status = "Фоновая карта не найдена. Подключи BSP с background в названии.".to_owned();
        }
    }

    fn show_intro_video(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut finished = false;
        if let Some(video) = self.menu_video.as_mut() {
            finished = video.update(&ctx);
        }
        if finished {
            self.menu_video = None;
            return;
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, egui::Color32::BLACK);
            if let Some(texture) = self.menu_video.as_ref().and_then(|video| video.texture.as_ref()) {
                let source_size = egui::vec2(1280.0, 720.0);
                let scale = (rect.width() / source_size.x).min(rect.height() / source_size.y);
                let size = source_size * scale;
                let image_rect = egui::Rect::from_center_size(rect.center(), size);
                painter.image(texture.id(), image_rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
        });
    }

    fn show_home(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(28, 35, 38));

            if let (Some(scene), Some(camera_settings)) = (self.menu_background_scene.clone(), self.menu_background_camera) {
                let delta = ctx.input(|input| input.stable_dt.clamp(0.0, 0.05));
                self.menu_camera_elapsed += delta;
                let camera = renderer::camera_from_transform(
                    camera_settings.origin,
                    camera_settings.pitch,
                    camera_settings.yaw + self.menu_camera_elapsed * 0.006,
                    rect,
                );
                painter.add(eframe::egui_wgpu::Callback::new_paint_callback(
                    rect,
                    renderer::SceneCallback { scene, camera, viewmodel: String::new(), animation: weapon::ViewModelAnimationState::default() },
                ));
                ctx.request_repaint_after(Duration::from_millis(33));
            }

            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(42));
            let left = rect.left() + rect.width() * 0.087;
            let title_top = rect.top() + rect.height() * 0.355;
            painter.text(
                egui::pos2(left, title_top),
                egui::Align2::LEFT_CENTER,
                "H Λ L F - L I F E²",
                egui::FontId::proportional((rect.height() * 0.071).clamp(38.0, 74.0)),
                egui::Color32::from_rgb(244, 246, 244),
            );

            let menu_top = rect.top() + rect.height() * 0.485;
            let entries = ["НОВАЯ ИГРА", "ЗАГРУЗИТЬ ИГРУ", "ДОСТИЖЕНИЯ", "НАСТРОЙКИ", "ВЫХОД"];
            let mut action = None;
            for (index, label) in entries.iter().enumerate() {
                let extra_gap = if index >= 3 { 28.0 } else { 0.0 };
                let y = menu_top + index as f32 * 42.0 + extra_gap;
                let position = egui::pos2(left, y);
                let response = ui.put(
                    egui::Rect::from_min_size(position, egui::vec2(310.0, 34.0)),
                    egui::Button::new(egui::RichText::new(*label).size(18.0).color(egui::Color32::WHITE))
                        .fill(egui::Color32::TRANSPARENT)
                        .stroke(egui::Stroke::NONE),
                );
                if response.hovered() {
                    painter.text(position + egui::vec2(-17.0, 16.0), egui::Align2::CENTER_CENTER, "›", egui::FontId::proportional(24.0), egui::Color32::WHITE);
                }
                if response.clicked() { action = Some(index); }
            }
            match action {
                Some(0) => self.open_map_dialog("НОВАЯ ИГРА"),
                Some(1) => self.open_map_dialog("ЗАГРУЗИТЬ ИГРУ"),
                Some(2) => self.status = "Система достижений пока не подключена".to_owned(),
                Some(3) => self.open_settings(),
                Some(4) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                _ => {}
            }
        });
    }

    fn show_maps(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.heading("Карты");
        ui.label("Открой BSP напрямую или загрузи карту из смонтированных архивов.");
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(egui::RichText::new("Выбрать папку maps...").strong()).clicked() { self.pick_maps_folder(); }
            if ui.button("Открыть BSP...").clicked() { self.pick_bsp(); }
            if ui.button("Обновить список").clicked() {
                if let Some(folder) = self.maps_folder.clone() { self.folder_maps = find_bsp_files(&folder, 12); }
                self.load_menu_background();
                self.status = format!("Найдено BSP: {}", self.folder_maps.len() + self.filesystem.list_files_with_extension("bsp").len());
            }
        });
        if let Some(folder) = &self.maps_folder { ui.label(format!("Папка: {}", folder.display())); }
        ui.add_space(8.0);
        let mut folder_selection = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new("КАРТЫ ИЗ ВЫБРАННОЙ ПАПКИ").strong());
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                if self.folder_maps.is_empty() { ui.weak("Выбери папку maps или каталог с BSP-файлами."); }
                for path in &self.folder_maps {
                    ui.horizontal(|ui| {
                        ui.label(path.file_stem().and_then(|v| v.to_str()).unwrap_or("map"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.small_button("Загрузить").clicked() { folder_selection = Some(path.clone()); } });
                    });
                }
            });
        });
        if let Some(path) = folder_selection { self.load_bsp_file(path); }
        ui.add_space(12.0);

        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new("ОТКРЫТЬ ПО ВИРТУАЛЬНОМУ ПУТИ").size(10.0).color(egui::Color32::GRAY).strong());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let input_width = (ui.available_width() - 112.0).max(80.0);
                ui.add_sized(
                    [input_width, 30.0],
                    egui::TextEdit::singleline(&mut self.virtual_map_path).hint_text("maps/example.bsp"),
                );
                if ui.button("Загрузить").clicked() {
                    let path = self.virtual_map_path.trim().to_owned();
                    if !path.is_empty() {
                        self.load_bsp_virtual(&path);
                    }
                }
            });
        });

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.heading("BSP в подключённых VPK");
            ui.label(egui::RichText::new(format!("{}", self.filesystem.list_files_with_extension("bsp").len())).color(egui::Color32::GRAY));
        });

        let maps = self.filesystem.list_files_with_extension("bsp");
        egui::Frame::group(ui.style()).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(190.0).show(ui, |ui| {
                if maps.is_empty() {
                    ui.weak("В подключённых архивах карты не найдены. Проверь, что VPK смонтированы, или открой BSP с диска.");
                }
                let mut selected_map = None;
                for path in &maps {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("BSP").color(egui::Color32::from_rgb(120, 173, 198)).strong());
                        ui.label(path);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Открыть").clicked() {
                                selected_map = Some(path.clone());
                            }
                        });
                    });
                    ui.separator();
                }
                if let Some(path) = selected_map {
                    self.virtual_map_path = path.clone();
                    self.load_bsp_virtual(&path);
                }
            });
        });

        if let Some(error) = &self.map_error {
            ui.add_space(10.0);
            egui::Frame::group(ui.style())
                .fill(egui::Color32::from_rgb(55, 30, 34))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Ошибка загрузки карты").color(egui::Color32::from_rgb(240, 150, 145)).strong());
                    ui.label(error);
                });
        }

        self.show_loaded_map(ui);
    }

    fn show_loaded_map(&mut self, ui: &mut egui::Ui) {
        let Some(map) = &self.loaded_map else {
            return;
        };

        ui.add_space(14.0);
        ui.separator();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.heading(map_display_name(&self.loaded_map_source));
            ui.label(egui::RichText::new(format!("BSP v{}", map.version)).color(egui::Color32::from_rgb(130, 180, 207)));
        });
        ui.label(&self.loaded_map_source);
        ui.add_space(8.0);
        let launch_game = ui.button(egui::RichText::new("Играть на этой карте").strong()).clicked();
        ui.add_space(10.0);

        ui.columns(4, |columns| {
            metric_card(&mut columns[0], "ВЕРШИНЫ", map.statistics.vertex_count);
            metric_card(&mut columns[1], "ГРАНИ", map.statistics.face_count);
            metric_card(&mut columns[2], "ТРЕУГОЛЬНИКИ", map.statistics.triangle_count);
            metric_card(&mut columns[3], "СУЩНОСТИ", map.statistics.entity_count);
        });
        ui.add_space(8.0);
        ui.label(format!(
            "Edges: {}    Surfedges: {}    Models: {}    Textures: {}    Revision: {}",
            map.statistics.edge_count,
            map.statistics.surfedge_count,
            map.statistics.model_count,
            map.statistics.texture_count,
            map.revision
        ));
        ui.label(format!("Коллизионные brush-объёмы: {}    Static props: {}", map.statistics.collision_brush_count, map.statistics.static_prop_count));
        ui.label(format!(
            "Skybox: {}    Грани с lightmap: {}",
            map.sky_name.as_deref().unwrap_or("не задан"),
            map.statistics.lightmapped_face_count
        ));
        if let Some(lightmap) = &map.mesh.lightmap {
            ui.label(format!("GPU lightmap atlas: {} × {}", lightmap.width, lightmap.height));
        }
        ui.label(format!(
            "Построено поверхностей: {} из {}. Треугольников: {}",
            map.statistics.rendered_face_count,
            map.statistics.face_count,
            map.statistics.triangle_count
        ));
        if !map.mesh.vertices.is_empty() {
            ui.label(format!(
                "Границы мира: [{:.1}, {:.1}, {:.1}] → [{:.1}, {:.1}, {:.1}]",
                map.mesh.bounds_min[0],
                map.mesh.bounds_min[1],
                map.mesh.bounds_min[2],
                map.mesh.bounds_max[0],
                map.mesh.bounds_max[1],
                map.mesh.bounds_max[2]
            ));
        }

        if !map.entity_classes.is_empty() {
            egui::CollapsingHeader::new("Классы entities")
                .default_open(false)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                        for (classname, count) in &map.entity_classes {
                            ui.horizontal(|ui| {
                                ui.label(classname);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(count.to_string());
                                });
                            });
                        }
                    });
                });
        }

        egui::CollapsingHeader::new("Lump-таблица")
            .default_open(false)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(250.0).show(ui, |ui| {
                    egui::Grid::new("bsp_lump_grid")
                        .striped(true)
                        .num_columns(5)
                        .show(ui, |ui| {
                            ui.strong("ID");
                            ui.strong("Lump");
                            ui.strong("Размер");
                            ui.strong("Версия");
                            ui.strong("Сжатие");
                            ui.end_row();
                            for lump in &map.lumps {
                                ui.label(lump.index.to_string());
                                ui.label(lump.name);
                                ui.label(format!("{} B", lump.length));
                                ui.label(lump.version.to_string());
                                ui.label(if lump.uncompressed_size > 0 {
                                    format!("LZMA → {} B", lump.uncompressed_size)
                                } else {
                                    "Нет".to_owned()
                                });
                                ui.end_row();
                            }
                        });
                });
            });

        if let Some(scene) = &self.render_scene {
            if scene.missing_textures > 0 {
                egui::CollapsingHeader::new(format!("Не найдены материалы ({})", scene.missing_textures))
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.label("Для этих материалов не удалось найти VMT/VTF или декодировать VTF. Проверь, что подключены архивы с materials/.");
                        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            for error in &scene.material_errors {
                                ui.label(egui::RichText::new(error).color(egui::Color32::from_rgb(220, 160, 150)).monospace());
                            }
                        });
                    });
            }
            if !scene.model_errors.is_empty() {
                egui::CollapsingHeader::new(format!("Модели, которые не удалось загрузить ({})", scene.model_errors.len()))
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.label("Проверь наличие .mdl, .vvd и одного из вариантов .vtx в подключённых VPK или папках игры.");
                        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            for error in &scene.model_errors {
                                ui.label(egui::RichText::new(error).color(egui::Color32::from_rgb(220, 160, 150)).monospace());
                            }
                        });
                    });
            }
        }

        if !map.warnings.is_empty() {
            egui::CollapsingHeader::new(format!("Сообщения парсера ({})", map.warnings.len()))
                .default_open(true)
                .show(ui, |ui| {
                    for warning in &map.warnings {
                        ui.label(egui::RichText::new(warning).color(egui::Color32::from_rgb(210, 178, 116)));
                    }
                });
        }
        if launch_game {
            self.start_game(ui.ctx());
        }
    }

    fn show_content(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.heading("Контент и VPK");
        ui.label("Собери общую файловую систему из архивов разных игр Source.");
        ui.weak("Список путей сохраняется автоматически и восстанавливается при следующем запуске.");
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Добавить VPK...").clicked() {
                self.pick_files();
            }
            if ui.button("Импорт папки...").clicked() {
                self.pick_vpk_folder();
            }
            if ui.button("Найти VPK в Steam").clicked() {
                self.auto_import_steam();
            }
            if ui.button("Убрать выбранный").clicked() {
                self.remove_selected();
            }
            if ui.button("Выше").clicked() {
                self.move_selected(-1);
            }
            if ui.button("Ниже").clicked() {
                self.move_selected(1);
            }
            if ui.button(egui::RichText::new("Подключить архивы").strong()).clicked() {
                self.mount_all();
            }
            if ui.button("Очистить").clicked() {
                self.clear_archives();
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            metric(ui, "Выбрано VPK", self.selected_files.len());
            metric(ui, "Смонтировано", self.filesystem.archive_count());
            metric(ui, "Записей в индексах", self.filesystem.file_count());
        });

        egui::Frame::group(ui.style()).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(205.0).show(ui, |ui| {
                if self.selected_files.is_empty() {
                    ui.weak("Список пуст. Добавь VPK вручную, импортируй папку игры или найди архивы в библиотеках Steam.");
                }
                let mut next_selection = self.selected_index;
                for (index, path) in self.selected_files.iter().enumerate() {
                    let label = path.file_name().and_then(|name| name.to_str()).unwrap_or("VPK archive");
                    let response = ui.selectable_label(
                        self.selected_index == Some(index),
                        format!("{label}    {}", path.display()),
                    );
                    if response.clicked() {
                        next_selection = Some(index);
                    }
                }
                self.selected_index = next_selection;
            });
        });

        ui.add_space(12.0);
        ui.heading("Проверка виртуальной файловой системы");
        ui.horizontal(|ui| {
            let input_width = (ui.available_width() - 112.0).max(80.0);
            ui.add_sized(
                [input_width, 30.0],
                egui::TextEdit::singleline(&mut self.virtual_path).hint_text("materials/... или maps/..."),
            );
            if ui.button("Прочитать").clicked() {
                self.read_virtual_file();
            }
        });
        egui::Frame::group(ui.style()).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(115.0).show(ui, |ui| {
                if self.preview.is_empty() {
                    ui.weak("Результат чтения файла появится здесь.");
                } else {
                    ui.label(egui::RichText::new(&self.preview).monospace());
                }
            });
        });

        ui.add_space(8.0);
        egui::CollapsingHeader::new("Отчёт подключения")
            .default_open(false)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    ui.label(egui::RichText::new(&self.mount_report).monospace());
                });
            });
        ui.add_space(6.0);
        ui.label(egui::RichText::new(&self.status).color(egui::Color32::from_rgb(145, 169, 184)));
    }

    fn show_engine(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.heading("О движке");
        ui.label("Source Runtime — независимая реализация чтения ресурсов и карт Source на Rust.");
        ui.label(format!("CPU workers: {} · GPU: WGPU", rayon::current_num_threads()));
        ui.add_space(16.0);
        info_card(ui, "CURRENT BUILD", "Файловый слой", "VPK v1/v2, несколько архивов, приоритеты и чтение по виртуальному пути.");
        ui.add_space(10.0);
        info_card(ui, "BSP PIPELINE", "Загрузчик уровней", "VBSP v19–v21, проверка 64 lumps, распаковка LZMA, entities, вершины, рёбра, surfedges, faces и текстурные имена.");
        ui.add_space(10.0);
        info_card(ui, "GPU PIPELINE", "Аппаратный рендерер", "WGPU, аппаратный Z-buffer, группировка поверхностей по материалам, VTF/VMT и alpha-test.");
        ui.add_space(10.0);
        info_card(ui, "CPU WORKERS", "Параллельная обработка", &format!("Rayon использует {} логических потоков для разбора BSP, подготовки граней и декодирования материалов.", rayon::current_num_threads()));
        ui.add_space(18.0);
        ui.label(egui::RichText::new("Форматы и совместимость").strong());
        ui.label("Целевая структура BSP сверяется с public/bspfile.h из указанного Source Engine. Версия 21 может включать расширения конкретной игры, поэтому парсер сохраняет неизвестные lumps и пока не интерпретирует каждое игровое расширение.");
        ui.hyperlink_to("nillerusr/source-engine", "https://github.com/nillerusr/source-engine");
        ui.hyperlink_to("Source SDK 2013 BSP structures", "https://github.com/ValveSoftware/source-sdk-2013/blob/master/src/public/bspfile.h");
    }
}

impl eframe::App for SourceMountApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        frame.set_wgpu_surface_config(eframe::egui_wgpu::SurfaceConfig {
            present_mode: eframe::egui_wgpu::wgpu::PresentMode::AutoNoVsync,
            desired_maximum_frame_latency: Some(2),
        });
        let ctx = ui.ctx().clone();

        if self.page == Page::Game {
            self.show_game(ui);
            return;
        }

        if self.menu_video.is_some()
            && ctx.input(|input| input.key_pressed(egui::Key::Escape) || input.key_pressed(egui::Key::Space))
        {
            self.menu_video = None;
        }
        if self.menu_video.is_some() {
            self.show_intro_video(ui);
            if self.menu_video.is_some() { return; }
        }

        self.page = Page::Home;
        self.show_home(ui);
        self.show_modal_backdrop(&ctx);
        self.show_map_dialog(&ctx);
        self.show_settings(&ctx);
    }
}

fn metric(ui: &mut egui::Ui, label: &str, value: usize) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(value.to_string()).size(19.0).strong());
        ui.label(egui::RichText::new(label).size(10.0).color(egui::Color32::GRAY));
    });
    ui.add_space(16.0);
}

fn metric_card(ui: &mut egui::Ui, label: &str, value: usize) {
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(value.to_string()).size(22.0).strong());
            ui.label(egui::RichText::new(label).size(9.0).color(egui::Color32::GRAY));
        });
}

fn info_card(ui: &mut egui::Ui, kicker: &str, title: &str, description: &str) {
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(kicker).size(9.0).color(egui::Color32::from_rgb(125, 174, 201)).strong());
            ui.add_space(5.0);
            ui.label(egui::RichText::new(title).size(17.0).strong());
            ui.add_space(4.0);
            ui.label(description);
        });
}

fn menu_camera_from_map(map: &BspMap) -> MenuCamera {
    let camera_entity = map.entities.iter()
        .find(|entity| entity.classname == "point_viewcontrol" || entity.classname == "point_viewcontrol_multiplayer")
        .or_else(|| map.entities.iter().find(|entity| entity.classname == "info_player_start"))
        .or_else(|| map.entities.iter().find(|entity| entity.classname == "info_player_deathmatch"));

    if let Some(entity) = camera_entity {
        if let Some(origin) = entity.origin.as_deref().and_then(parse_source_vector3) {
            let (pitch, yaw) = if let Some(angles) = entity.angles.as_deref().and_then(parse_source_vector3) {
                (-angles[0].to_radians(), angles[1].to_radians())
            } else {
                (0.0, entity.angle.as_deref().and_then(|value| value.parse::<f32>().ok()).unwrap_or(0.0).to_radians())
            };
            return MenuCamera { origin, pitch, yaw };
        }
    }

    let min = map.mesh.bounds_min;
    let max = map.mesh.bounds_max;
    let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5];
    let radius = (0..3).map(|axis| (max[axis] - min[axis]).abs()).fold(256.0f32, f32::max).max(512.0);
    let origin = [center[0] + radius * 1.25, center[1] - radius * 1.25, center[2] + radius * 0.55];
    let dx = center[0] - origin[0];
    let dy = center[1] - origin[1];
    let dz = center[2] - origin[2];
    MenuCamera { origin, pitch: dz.atan2((dx * dx + dy * dy).sqrt()), yaw: dy.atan2(dx) }
}

fn parse_source_vector3(source: &str) -> Option<[f32; 3]> {
    let mut values = source.split_whitespace().map(str::parse::<f32>);
    let result = [values.next()?.ok()?, values.next()?.ok()?, values.next()?.ok()?];
    result.iter().all(|value| value.is_finite()).then_some(result)
}

fn resolve_media_file(relative: &str) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(current) = env::current_dir() {
        candidates.push(current.join(relative));
        candidates.push(current.join("media/valve.bik"));
        candidates.push(current.join("hl2/media/valve.bik"));
        candidates.push(current.join("valve.bik"));
    }
    if let Ok(executable) = env::current_exe() {
        if let Some(parent) = executable.parent() {
            candidates.push(parent.join(relative));
            candidates.push(parent.join("media/valve.bik"));
            candidates.push(parent.join("..").join(relative));
            candidates.push(parent.join("..").join("media/valve.bik"));
            candidates.push(parent.join("..").join("..").join(relative));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn find_executable(name: &str) -> Option<PathBuf> {
    if let Some(value) = env::var_os(name.to_ascii_uppercase()) {
        let path = PathBuf::from(value);
        if path.is_file() { return Some(path); }
    }
    let executable_name = if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
    let mut roots = Vec::new();
    if let Ok(current) = env::current_dir() {
        roots.push(current.clone());
        roots.push(current.join("src").join("media"));
        roots.push(current.join("ffmpeg").join("bin"));
    }
    if let Ok(executable) = env::current_exe() {
        if let Some(parent) = executable.parent() {
            roots.push(parent.to_path_buf());
            roots.push(parent.join("bin"));
            roots.push(parent.join("src").join("media"));
            roots.push(parent.join("..").join("src").join("media"));
            roots.push(parent.join("..").join("..").join("src").join("media"));
            roots.push(parent.join("ffmpeg").join("bin"));
            roots.push(parent.join("..").join("ffmpeg").join("bin"));
        }
    }
    if let Some(paths) = env::var_os("PATH") { roots.extend(env::split_paths(&paths)); }
    roots.into_iter().map(|root| root.join(&executable_name)).find(|path| path.is_file())
}

fn settings_file_path() -> Option<PathBuf> {
    let base = env::var_os("APPDATA")
        .or_else(|| env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .or_else(|| env::current_exe().ok().and_then(|path| path.parent().map(Path::to_path_buf)))?;
    Some(base.join("SourceMount").join("vpk_paths.txt"))
}

fn mouse_invert_settings_path() -> Option<PathBuf> {
    let base = env::var_os("APPDATA")
        .or_else(|| env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .or_else(|| env::current_exe().ok().and_then(|path| path.parent().map(Path::to_path_buf)))?;
    Some(base.join("SourceMount").join("settings.cfg"))
}

fn load_mouse_invert() -> bool {
    mouse_invert_settings_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|contents| contents.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "invert_mouse").then(|| value.trim().eq_ignore_ascii_case("true"))
        }))
        .unwrap_or(false)
}

fn save_mouse_invert(enabled: bool) -> Result<(), String> {
    let path = mouse_invert_settings_path().ok_or_else(|| "не найдена папка настроек".to_owned())?;
    if let Some(parent) = path.parent() { fs::create_dir_all(parent).map_err(|error| error.to_string())?; }
    fs::write(path, format!("invert_mouse={}\n", if enabled { "true" } else { "false" }))
        .map_err(|error| error.to_string())
}

fn maps_folder_settings_path() -> Option<PathBuf> {
    let base = env::var_os("APPDATA").map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("SourceMount").join("maps_folder.txt"))
}

fn load_maps_folder() -> Option<PathBuf> {
    let path = maps_folder_settings_path()?;
    let value = fs::read_to_string(path).ok()?;
    let folder = PathBuf::from(value.trim());
    folder.is_dir().then_some(folder)
}

fn save_maps_folder(folder: &Path) -> Result<(), String> {
    let path = maps_folder_settings_path().ok_or_else(|| "не найдена папка настроек".to_owned())?;
    if let Some(parent) = path.parent() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    fs::write(path, folder.to_string_lossy().as_bytes()).map_err(|e| e.to_string())
}

fn find_bsp_files(root: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else { continue; };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                if depth < max_depth { pending.push((path, depth + 1)); }
            } else if path.extension().and_then(|v| v.to_str()).is_some_and(|v| v.eq_ignore_ascii_case("bsp")) {
                found.push(path);
            }
        }
    }
    found.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    found
}

fn load_saved_paths() -> Vec<PathBuf> {
    let Some(settings_path) = settings_file_path() else {
        return Vec::new();
    };
    let Ok(contents) = fs::read_to_string(settings_path) else {
        return Vec::new();
    };

    let mut paths: Vec<PathBuf> = Vec::new();
    for line in contents.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let path = PathBuf::from(line);
        if path.is_file()
            && path.extension().and_then(|value| value.to_str()).is_some_and(|value| value.eq_ignore_ascii_case("vpk"))
            && !is_numbered_chunk(&path)
            && !paths.iter().any(|current| same_path(current, &path))
        {
            paths.push(path);
        }
    }
    paths
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    left == right
}

fn find_vpk_files(root: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];

    while let Some((directory, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };

            if file_type.is_file() {
                if path.extension().and_then(|value| value.to_str()).is_some_and(|value| value.eq_ignore_ascii_case("vpk"))
                    && !is_numbered_chunk(&path)
                {
                    found.push(path);
                }
            } else if file_type.is_dir() && depth < max_depth {
                let name = path.file_name().and_then(|value| value.to_str()).unwrap_or_default();
                if !matches!(name.to_ascii_lowercase().as_str(), "workshop" | "downloading" | "shadercache" | "logs" | "screenshots" | "_commonredist" | "target" | ".git") {
                    pending.push((path, depth + 1));
                }
            }
        }
    }

    found.sort();
    found.dedup_by(|left, right| same_path(left, right));
    found
}

fn find_steam_libraries() -> Vec<PathBuf> {
    let mut steam_roots = Vec::new();
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(value) = env::var_os(variable) {
            steam_roots.push(PathBuf::from(value).join("Steam"));
        }
    }
    if let Some(value) = env::var_os("LOCALAPPDATA") {
        steam_roots.push(PathBuf::from(value).join("Steam"));
    }
    if let Some(value) = env::var_os("HOME") {
        let home = PathBuf::from(value);
        steam_roots.push(home.join(".steam").join("steam"));
        steam_roots.push(home.join(".local").join("share").join("Steam"));
    }

    let mut libraries = Vec::new();
    for steam_root in steam_roots {
        if steam_root.join("steamapps").is_dir() {
            libraries.push(steam_root.clone());
        }

        let library_file = steam_root.join("steamapps").join("libraryfolders.vdf");
        let Ok(contents) = fs::read_to_string(library_file) else {
            continue;
        };

        for line in contents.lines() {
            let Some(key_position) = line.find("\"path\"") else {
                continue;
            };
            let tail = &line[key_position + 6..];
            let Some(first_quote) = tail.find('"') else {
                continue;
            };
            let value_tail = &tail[first_quote + 1..];
            let Some(second_quote) = value_tail.find('"') else {
                continue;
            };
            let library = PathBuf::from(value_tail[..second_quote].replace("\\\\", "\\"));
            if library.join("steamapps").is_dir() {
                libraries.push(library);
            }
        }
    }

    libraries.sort();
    libraries.dedup_by(|left, right| same_path(left, right));
    libraries
}

fn map_display_name(source: &str) -> String {
    Path::new(source)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(source)
        .to_owned()
}

fn is_numbered_chunk(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
        return false;
    };
    let Some((_, suffix)) = stem.rsplit_once('_') else {
        return false;
    };
    suffix.len() == 3 && suffix.bytes().all(|value| value.is_ascii_digit())
}

fn main() -> eframe::Result<()> {
    let worker_count = std::thread::available_parallelism().map(|count| count.get()).unwrap_or(1);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(worker_count)
        .thread_name(|index| format!("source-runtime-worker-{index}"))
        .build_global();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 820.0])
            .with_min_inner_size([900.0, 650.0]),
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 24,
        ..Default::default()
    };

    eframe::run_native(
        "Source Runtime",
        options,
        Box::new(|creation_context| {
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = egui::Color32::from_rgb(17, 22, 28);
            visuals.window_fill = egui::Color32::from_rgb(22, 29, 37);
            visuals.extreme_bg_color = egui::Color32::from_rgb(10, 14, 18);
            visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(34, 43, 52);
            visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(47, 65, 78);
            visuals.widgets.active.bg_fill = egui::Color32::from_rgb(52, 89, 111);
            creation_context.egui_ctx.set_visuals(visuals);
            if let Err(error) = renderer::initialize(creation_context) {
                let mut app = SourceMountApp::default();
                app.render_error = Some(error.clone());
                app.status = format!("Ошибка инициализации WGPU: {error}");
                return Ok(Box::new(app));
            }
            Ok(Box::new(SourceMountApp::default()))
        }),
    )
}
