use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use crate::ui::{self, slint::PageChange};

use super::{
    file_page::{FileEntry, FilePage, PagePosition},
    CoreManager, Stage, DIR_SDCARD,
};

impl CoreManager {
    pub(super) fn next_file_select(&mut self) {
        let core = self.core_info.as_ref().unwrap();
        let index = loop {
            // Find the index of the next file to load.
            let index = match self.stage {
                Stage::LoadInit => 0,
                Stage::LoadSelectFile(i) => i + 1,
                _ => panic!(),
            };
            if index >= core.files.len() {
                log::info!("File selection complete");
                self.stage = Stage::LoadBitstream;
                self.finish_loading();
                return;
            }
            self.stage = Stage::LoadSelectFile(index);
            let file = &core.files[index];
            if !file.user_selected {
                continue;
            }
            if self.run_cartridge && (file.id == 0 || file.dependent_on_0) {
                // TODO: validate and make sure there's a file 0
                continue;
            }
            break index;
        };
        let file = &core.files[index];

        // Get the starting path for the file browser.
        let last_path = self
            .core_settings
            .as_ref()
            .and_then(|x| x.file_paths.iter().find(|(id, _)| *id == file.id))
            .map(|(_, path)| path.as_path());
        let last_dir = last_path.and_then(|p| p.parent());

        // Use the last path, or the last dir, or finally the root path.
        let (directory, selected) = match (last_path, last_dir) {
            (Some(file), Some(parent)) if file.is_file() => (parent, file_entry(file, false)),
            (_, Some(parent)) if parent.is_dir() => (parent, None),
            _ => (Path::new(DIR_SDCARD), None),
        };
        let directory = directory.to_path_buf();

        ui::send(ui::Message::CoreFileSelectBegin {
            label: file.label.to_string(),
            directory: directory.clone(),
        });
        self.open_file_directory(directory, selected);
    }

    /// Called when a file has been selected for the core.
    /// This could be a file or a directory.
    pub fn handle_file_selected(&mut self, path: PathBuf) {
        let is_none = path.as_os_str().is_empty();
        if is_none || path.is_file() {
            log::info!("File selected: {}", path.display());
            let Stage::LoadSelectFile(file_index) = self.stage else {
                panic!()
            };

            // Update settings
            let settings = self.core_settings.as_mut().unwrap();
            let file_id = self.core_info.as_ref().unwrap().files[file_index].id;
            settings.file_paths.retain(|x| x.0 != file_id);

            if is_none {
                self.selected_files[file_index] = None;
            } else {
                settings.file_paths.push((file_id, path.clone()));
                self.selected_files[file_index] = Some(path);
            }

            self.next_file_select();
        } else if path.is_dir() {
            // Highlight the directory we're just leaving.
            let selected = if self.file_directory.parent() == Some(&path) {
                file_entry(&self.file_directory, true)
            } else {
                None
            };
            self.open_file_directory(path, selected);
        }
    }

    /// Called if a file selection is cancelled.
    pub fn cancel_file_select(&mut self) {
        if !matches!(self.stage, Stage::LoadSelectFile(_)) {
            return;
        }
        // TODO support multiple file select (go back to previous file)
        log::info!("File select cancelled");
        self.reset_state();
    }

    pub fn change_file_page(&mut self, change: PageChange) {
        let current = self.file_page.clone();
        let position = match change {
            PageChange::Next if current.index + 1 < current.count => PagePosition::After(&current),
            PageChange::Next => PagePosition::First,
            PageChange::Previous if current.index > 0 => PagePosition::Before(&current),
            PageChange::Previous => PagePosition::Last,
        };
        let page = self.load_file_page(position);
        let selected = match change {
            PageChange::Next => 0,
            PageChange::Previous => page.entries.len().saturating_sub(1),
        };
        self.send_file_page(page, selected);
    }

    fn open_file_directory(&mut self, directory: PathBuf, selected: Option<FileEntry>) {
        self.file_directory = directory;
        let page = self.load_file_page(match &selected {
            Some(entry) => PagePosition::Containing(entry),
            None => PagePosition::First,
        });
        let selected = selected
            .and_then(|entry| page.entries.iter().position(|e| *e == entry))
            .unwrap_or(0);
        self.send_file_page(page, selected);
    }

    fn send_file_page(&mut self, page: FilePage, selected: usize) {
        self.file_page = Arc::new(page);
        ui::send(ui::Message::CoreFileSelectList {
            page: self.file_page.clone(),
            selected,
        });
    }

    fn load_file_page(&self, position: PagePosition) -> FilePage {
        let start_time = Instant::now();
        match self.list_core_files(position) {
            Ok(page) => {
                log::info!(
                    "Listed page {}/{} in {} ms",
                    page.index + 1,
                    page.count,
                    start_time.elapsed().as_millis(),
                );
                page
            }
            Err(e) => {
                log::warn!("Error listing directory: {:?}", e);
                ui::send(ui::Message::CoreFileSelectError(format!(
                    "Error listing directory:\n{}",
                    e,
                )));
                FilePage::default()
            }
        }
    }

    fn list_core_files(&self, position: PagePosition) -> std::io::Result<FilePage> {
        // Assumes we're in a valid file selection stage.
        let file_index = match self.stage {
            Stage::LoadSelectFile(i) => i,
            _ => panic!(),
        };

        // Prepend . to extensions to make matching easier
        let extensions = self.core_info.as_ref().unwrap().files[file_index]
            .extensions
            .iter()
            .map(|e| {
                let mut extension = arrayvec::ArrayString::<9>::new();
                extension.push('.');
                extension.push_str(e.as_str());
                extension
            })
            .collect::<arrayvec::ArrayVec<_, 4>>();

        let mut page = FilePage::load(position, || {
            let files = self.file_directory.read_dir()?.filter_map(|e| {
                let e = e.ok()?;
                let name = e.file_name();
                let name = name.to_str()?;
                let kind = e.metadata().ok()?.file_type();
                if name.starts_with(".") {
                    return None;
                }
                if kind.is_file() && !extensions.iter().any(|&e| name.ends_with(e.as_str())) {
                    return None;
                }

                Some(FileEntry {
                    name: name.to_string(),
                    is_dir: kind.is_dir(),
                })
            });
            Ok(files)
        })?;

        // If this file is optional, make a "nope" entry.
        if page.index == 0 && self.core_info.as_ref().unwrap().files[file_index].optional {
            let no_file = FileEntry {
                name: String::new(),
                is_dir: false,
            };
            page.entries.insert(0, no_file);
        }
        Ok(page)
    }
}

fn file_entry(path: &Path, is_dir: bool) -> Option<FileEntry> {
    let name = path.file_name()?.to_str()?.to_string();
    Some(FileEntry { name, is_dir })
}
