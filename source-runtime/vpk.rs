use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const VPK_MAGIC: u32 = 0x55AA1234;
const EMBEDDED_ARCHIVE_INDEX: u16 = 0x7FFF;

struct VpkEntry {
    archive_index: u16,
    offset: u32,
    length: u32,
    preload: Vec<u8>,
}

pub struct VpkArchive {
    path: PathBuf,
    header_size: u64,
    tree_size: u64,
    file_data_section_size: Option<u64>,
    entries: BTreeMap<String, VpkEntry>,
}

impl VpkArchive {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let mut file = File::open(&path)
            .map_err(|error| format!("Не удалось открыть файл: {error}"))?;
        let file_size = file
            .metadata()
            .map_err(|error| format!("Не удалось прочитать размер файла: {error}"))?
            .len();

        if file_size < 12 {
            return Err("Файл слишком короткий для заголовка VPK".to_owned());
        }

        let mut base_header = [0u8; 12];
        file.read_exact(&mut base_header)
            .map_err(|error| format!("Не удалось прочитать заголовок VPK: {error}"))?;

        let magic = u32::from_le_bytes(base_header[0..4].try_into().unwrap());
        if magic != VPK_MAGIC {
            return Err("Неверная сигнатура VPK. Выбери *_dir.vpk или самостоятельный VPK, а не нумерованную часть.".to_owned());
        }

        let version = u32::from_le_bytes(base_header[4..8].try_into().unwrap());
        let tree_size = u32::from_le_bytes(base_header[8..12].try_into().unwrap()) as u64;

        let (header_size, file_data_section_size) = match version {
            1 => (12u64, None),
            2 => {
                let mut extra_header = [0u8; 16];
                file.read_exact(&mut extra_header)
                    .map_err(|error| format!("Неполный заголовок VPK v2: {error}"))?;
                let data_size = u32::from_le_bytes(extra_header[0..4].try_into().unwrap()) as u64;
                (28u64, Some(data_size))
            }
            _ => return Err(format!("Версия VPK {version} не поддерживается")),
        };

        let tree_end = header_size
            .checked_add(tree_size)
            .ok_or_else(|| "Переполнение размера дерева VPK".to_owned())?;
        if tree_end > file_size {
            return Err("Дерево VPK выходит за пределы файла".to_owned());
        }

        let tree_len = usize::try_from(tree_size)
            .map_err(|_| "Дерево VPK слишком большое для этой платформы".to_owned())?;
        let mut tree = vec![0u8; tree_len];
        file.seek(SeekFrom::Start(header_size))
            .map_err(|error| format!("Не удалось перейти к дереву VPK: {error}"))?;
        file.read_exact(&mut tree)
            .map_err(|error| format!("Не удалось прочитать дерево VPK: {error}"))?;

        let entries = parse_tree(&tree)?;
        if entries.is_empty() {
            return Err("В VPK не найдено ни одного файла".to_owned());
        }

        let archive = Self {
            path,
            header_size,
            tree_size,
            file_data_section_size,
            entries,
        };
        archive.validate_chunks()?;
        Ok(archive)
    }

    pub fn file_count(&self) -> usize {
        self.entries.len()
    }

    pub fn file_paths(&self) -> impl Iterator<Item = &str> + '_ {
        self.entries.keys().map(String::as_str)
    }

    pub fn contains(&self, virtual_path: &str) -> bool {
        normalize_virtual_path(virtual_path)
            .is_some_and(|path| self.entries.contains_key(&path))
    }

    pub fn read_file(&self, virtual_path: &str) -> Result<Vec<u8>, String> {
        let key = normalize_virtual_path(virtual_path)
            .ok_or_else(|| "Некорректный виртуальный путь".to_owned())?;
        let entry = self
            .entries
            .get(&key)
            .ok_or_else(|| format!("Файл отсутствует в архиве: {virtual_path}"))?;

        let total_size = entry
            .preload
            .len()
            .checked_add(entry.length as usize)
            .ok_or_else(|| "Размер файла переполнен".to_owned())?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(total_size)
            .map_err(|error| format!("Не удалось выделить память для файла: {error}"))?;
        output.extend_from_slice(&entry.preload);

        if entry.length == 0 {
            return Ok(output);
        }

        let (data_path, data_offset) = if entry.archive_index == EMBEDDED_ARCHIVE_INDEX {
            if let Some(section_size) = self.file_data_section_size {
                let end = (entry.offset as u64)
                    .checked_add(entry.length as u64)
                    .ok_or_else(|| "Переполнение диапазона данных VPK".to_owned())?;
                if end > section_size {
                    return Err("Запрошенные данные выходят за пределы data-секции VPK".to_owned());
                }
            }
            (
                self.path.clone(),
                self.header_size + self.tree_size + entry.offset as u64,
            )
        } else {
            (
                chunk_path(&self.path, entry.archive_index),
                entry.offset as u64,
            )
        };

        let mut data_file = File::open(&data_path).map_err(|error| {
            format!("Не удалось открыть часть архива {}: {error}", data_path.display())
        })?;
        let data_file_size = data_file
            .metadata()
            .map_err(|error| format!("Не удалось получить размер {}: {error}", data_path.display()))?
            .len();
        let data_end = data_offset
            .checked_add(entry.length as u64)
            .ok_or_else(|| "Переполнение диапазона данных архива".to_owned())?;
        if data_end > data_file_size {
            return Err(format!("Данные файла выходят за пределы архива {}", data_path.display()));
        }

        data_file
            .seek(SeekFrom::Start(data_offset))
            .map_err(|error| format!("Не удалось перейти к данным файла: {error}"))?;
        let old_len = output.len();
        output.resize(total_size, 0);
        data_file
            .read_exact(&mut output[old_len..])
            .map_err(|error| format!("Не удалось прочитать данные файла: {error}"))?;

        Ok(output)
    }

    fn validate_chunks(&self) -> Result<(), String> {
        let required = self
            .entries
            .values()
            .filter(|entry| entry.length > 0 && entry.archive_index != EMBEDDED_ARCHIVE_INDEX)
            .map(|entry| entry.archive_index)
            .collect::<BTreeSet<_>>();

        for index in required {
            let path = chunk_path(&self.path, index);
            if !path.is_file() {
                return Err(format!("Не найдена часть архива {}", path.display()));
            }
        }

        Ok(())
    }
}

fn parse_tree(tree: &[u8]) -> Result<BTreeMap<String, VpkEntry>, String> {
    let mut cursor = 0usize;
    let mut entries = BTreeMap::new();

    loop {
        let extension = read_cstring(tree, &mut cursor)?;
        if extension.is_empty() {
            break;
        }

        let extension = if extension == " " { String::new() } else { extension };

        loop {
            let directory = read_cstring(tree, &mut cursor)?;
            if directory.is_empty() {
                break;
            }

            let directory = if directory == " " {
                String::new()
            } else {
                directory
            };

            loop {
                let filename = read_cstring(tree, &mut cursor)?;
                if filename.is_empty() {
                    break;
                }

                let crc = read_u32(tree, &mut cursor)?;
                let preload_size = read_u16(tree, &mut cursor)? as usize;
                let archive_index = read_u16(tree, &mut cursor)?;
                let offset = read_u32(tree, &mut cursor)?;
                let length = read_u32(tree, &mut cursor)?;
                let terminator = read_u16(tree, &mut cursor)?;

                if terminator != 0xFFFF {
                    return Err("Повреждённая запись в дереве VPK".to_owned());
                }

                let preload_end = cursor
                    .checked_add(preload_size)
                    .ok_or_else(|| "Переполнение preload-данных VPK".to_owned())?;
                let preload_slice = tree
                    .get(cursor..preload_end)
                    .ok_or_else(|| "Preload-данные выходят за пределы дерева VPK".to_owned())?;
                let preload = preload_slice.to_vec();
                cursor = preload_end;

                let filename = if extension.is_empty() {
                    filename
                } else {
                    format!("{filename}.{extension}")
                };
                let full_path = if directory.is_empty() {
                    filename
                } else {
                    format!("{directory}/{filename}")
                };

                if let Some(key) = normalize_virtual_path(&full_path) {
                    entries.insert(
                        key,
                        VpkEntry {
                            archive_index,
                            offset,
                            length,
                            preload,
                        },
                    );
                }
                let _ = crc;
            }
        }
    }

    Ok(entries)
}

fn read_cstring(data: &[u8], cursor: &mut usize) -> Result<String, String> {
    let tail = data
        .get(*cursor..)
        .ok_or_else(|| "Неожиданный конец дерева VPK".to_owned())?;
    let end = tail
        .iter()
        .position(|value| *value == 0)
        .ok_or_else(|| "Строка в дереве VPK не завершена нулевым байтом".to_owned())?;
    let value = String::from_utf8_lossy(&tail[..end]).into_owned();
    *cursor += end + 1;
    Ok(value)
}

fn read_u16(data: &[u8], cursor: &mut usize) -> Result<u16, String> {
    let end = cursor
        .checked_add(2)
        .ok_or_else(|| "Переполнение позиции чтения VPK".to_owned())?;
    let bytes = data
        .get(*cursor..end)
        .ok_or_else(|| "Повреждённая запись VPK".to_owned())?;
    *cursor = end;
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
}

fn read_u32(data: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let end = cursor
        .checked_add(4)
        .ok_or_else(|| "Переполнение позиции чтения VPK".to_owned())?;
    let bytes = data
        .get(*cursor..end)
        .ok_or_else(|| "Повреждённая запись VPK".to_owned())?;
    *cursor = end;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

fn normalize_virtual_path(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.replace('\\', "/").split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            value => parts.push(value.to_ascii_lowercase()),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn chunk_path(directory_archive: &Path, index: u16) -> PathBuf {
    let parent = directory_archive.parent().unwrap_or_else(|| Path::new("."));
    let stem = directory_archive
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("pak01");
    let package_stem = stem.strip_suffix("_dir").unwrap_or(stem);
    parent.join(format!("{package_stem}_{index:03}.vpk"))
}

#[cfg(test)]
mod tests {
    use super::{normalize_virtual_path, parse_tree};

    #[test]
    fn normalizes_source_paths() {
        assert_eq!(
            normalize_virtual_path("Materials\\Models\\Test.VMT"),
            Some("materials/models/test.vmt".to_owned())
        );
        assert_eq!(normalize_virtual_path("materials/../gameinfo.txt"), None);
    }

    #[test]
    fn parses_inline_file_entry() {
        let mut tree = Vec::new();
        tree.extend_from_slice(b"txt\0 \0hello\0");
        tree.extend_from_slice(&0u32.to_le_bytes());
        tree.extend_from_slice(&5u16.to_le_bytes());
        tree.extend_from_slice(&0x7FFFu16.to_le_bytes());
        tree.extend_from_slice(&0u32.to_le_bytes());
        tree.extend_from_slice(&0u32.to_le_bytes());
        tree.extend_from_slice(&0xFFFFu16.to_le_bytes());
        tree.extend_from_slice(b"world");
        tree.extend_from_slice(b"\0\0\0");

        let entries = parse_tree(&tree).unwrap();
        let entry = entries.get("hello.txt").unwrap();
        assert_eq!(entry.preload, b"world");
        assert_eq!(entry.length, 0);
    }
}
