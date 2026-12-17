use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use rayon::prelude::*;

const HEADER_LUMPS: usize = 64;
const HEADER_SIZE: usize = 8 + HEADER_LUMPS * 16 + 4;
const BSP_MIN_VERSION: i32 = 19;
const BSP_MAX_VERSION: i32 = 21;
const LUMP_ENTITIES: usize = 0;
const LUMP_PLANES: usize = 1;
const LUMP_TEXDATA: usize = 2;
const LUMP_NODES: usize = 5;
const LUMP_VERTEXES: usize = 3;
const LUMP_TEXINFO: usize = 6;
const LUMP_FACES: usize = 7;
const LUMP_LIGHTING: usize = 8;
const LUMP_LEAVES: usize = 10;
const LUMP_EDGES: usize = 12;
const LUMP_SURFEDGES: usize = 13;
const LUMP_MODELS: usize = 14;
const LUMP_LEAF_BRUSHES: usize = 17;
const LUMP_BRUSHES: usize = 18;
const LUMP_BRUSHSIDES: usize = 19;
const LUMP_TEXDATA_STRING_DATA: usize = 43;
const LUMP_TEXDATA_STRING_TABLE: usize = 44;
const LUMP_GAME_LUMP: usize = 35;
const LUMP_LIGHTING_HDR: usize = 53;
const LUMP_FACES_HDR: usize = 58;
const VERTEX_SIZE: usize = 12;
const EDGE_SIZE: usize = 4;
const FACE_SIZE: usize = 56;
const TEXINFO_SIZE: usize = 72;
const TEXDATA_SIZE: usize = 32;
const PLANE_SIZE: usize = 20;
const MODEL_SIZE: usize = 48;
const LEAF_VERSION_0_SIZE: usize = 56;
const LEAF_VERSION_1_SIZE: usize = 32;
const NODE_SIZE: usize = 32;
const BRUSH_SIZE: usize = 12;
const BRUSHSIDE_SIZE: usize = 8;
const MAX_DECOMPRESSED_LUMP: usize = 512 * 1024 * 1024;

const LUMP_NAMES: [&str; HEADER_LUMPS] = [
    "Entities",
    "Planes",
    "Texture data",
    "Vertices",
    "Visibility",
    "Nodes",
    "Texture info",
    "Faces",
    "Lighting LDR",
    "Occlusion",
    "Leaves",
    "Face IDs",
    "Edges",
    "Surface edges",
    "Models",
    "World lights",
    "Leaf faces",
    "Leaf brushes",
    "Brushes",
    "Brush sides",
    "Areas",
    "Area portals",
    "Unused 22",
    "Unused 23",
    "Unused 24",
    "Unused 25",
    "Displacement info",
    "Original faces",
    "Physics displacement",
    "Physics collision",
    "Vertex normals",
    "Vertex normal indices",
    "Displacement lightmap alpha",
    "Displacement vertices",
    "Displacement lightmap positions",
    "Game data",
    "Leaf water data",
    "Primitives",
    "Primitive vertices",
    "Primitive indices",
    "Embedded files",
    "Clip portal vertices",
    "Cubemaps",
    "Texture name data",
    "Texture name table",
    "Overlays",
    "Leaf min distance to water",
    "Face macro texture info",
    "Displacement triangles",
    "Physics collision surface",
    "Water overlays",
    "Leaf ambient index HDR",
    "Leaf ambient index",
    "Lighting HDR",
    "World lights HDR",
    "Leaf ambient lighting HDR",
    "Leaf ambient lighting",
    "Xbox pakfile",
    "Faces HDR",
    "Map flags",
    "Overlay fades",
    "Unknown 61",
    "Unknown 62",
    "Unknown 63",
];

#[derive(Clone, Debug)]
pub struct BspLump {
    pub index: usize,
    pub name: &'static str,
    pub offset: u32,
    pub length: u32,
    pub version: i32,
    pub uncompressed_size: u32,
}

#[derive(Clone, Debug)]
pub struct BspEntity {
    pub classname: String,
    pub targetname: Option<String>,
    pub origin: Option<String>,
    pub angles: Option<String>,
    pub angle: Option<String>,
    pub model: Option<String>,
    pub skin: Option<i32>,
    pub scale: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct BspModelInstance {
    pub model: String,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub skin: usize,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct BspCollisionPlane {
    pub normal: [f32; 3],
    pub distance: f32,
}

#[derive(Clone, Debug)]
pub struct BspCollisionBrush {
    pub planes: Vec<BspCollisionPlane>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BspVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub light_uv: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct BspSurface {
    pub first_index: u32,
    pub index_count: u32,
    pub material: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BspLightmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct BspMesh {
    pub vertices: Vec<BspVertex>,
    pub indices: Vec<u32>,
    pub surfaces: Vec<BspSurface>,
    pub lightmap: Option<BspLightmap>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct BspStatistics {
    pub entity_count: usize,
    pub vertex_count: usize,
    pub edge_count: usize,
    pub surfedge_count: usize,
    pub face_count: usize,
    pub rendered_face_count: usize,
    pub triangle_count: usize,
    pub lightmapped_face_count: usize,
    pub model_count: usize,
    pub texture_count: usize,
    pub compressed_lump_count: usize,
    pub collision_brush_count: usize,
    pub static_prop_count: usize,
}

#[derive(Clone, Debug)]
pub struct BspMap {
    pub version: i32,
    pub revision: i32,
    pub sky_name: Option<String>,
    pub lumps: Vec<BspLump>,
    pub entities: Vec<BspEntity>,
    pub entity_classes: Vec<(String, usize)>,
    pub statistics: BspStatistics,
    pub mesh: BspMesh,
    pub collision_brushes: Vec<BspCollisionBrush>,
    pub static_props: Vec<BspModelInstance>,
    pub warnings: Vec<String>,
}

impl BspMap {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < HEADER_SIZE {
            return Err(format!("BSP слишком короткий: {} байт, требуется минимум {HEADER_SIZE}", bytes.len()));
        }
        if bytes.get(0..4) != Some(&b"VBSP"[..]) {
            return Err("Неверная сигнатура BSP. Ожидается VBSP, это не карта Source 1.".to_owned());
        }

        let version = read_i32(bytes, 4)?;
        if !(BSP_MIN_VERSION..=BSP_MAX_VERSION).contains(&version) {
            return Err(format!("Версия BSP {version} не поддерживается. Поддерживаются версии 19–21."));
        }

        let mut lumps = Vec::with_capacity(HEADER_LUMPS);
        let warnings = Vec::new();
        let mut compressed_lump_count = 0usize;

        for index in 0..HEADER_LUMPS {
            let header_offset = 8 + index * 16;
            let offset = read_u32(bytes, header_offset)?;
            let length = read_u32(bytes, header_offset + 4)?;
            let lump_version = read_i32(bytes, header_offset + 8)?;
            let uncompressed_size = read_u32(bytes, header_offset + 12)?;
            let end = (offset as u64)
                .checked_add(length as u64)
                .ok_or_else(|| format!("Переполнение диапазона lump {index}"))?;

            if length > 0 && (offset as usize) < HEADER_SIZE {
                return Err(format!("Lump {index} ({}) пересекается с заголовком BSP", LUMP_NAMES[index]));
            }
            if end > bytes.len() as u64 {
                return Err(format!("Lump {index} ({}) выходит за пределы BSP", LUMP_NAMES[index]));
            }
            if uncompressed_size > 0 {
                compressed_lump_count += 1;
            }

            lumps.push(BspLump {
                index,
                name: LUMP_NAMES[index],
                offset,
                length,
                version: lump_version,
                uncompressed_size,
            });
        }

        let revision = read_i32(bytes, 8 + HEADER_LUMPS * 16)?;
        let mut map = Self {
            version,
            revision,
            sky_name: None,
            lumps,
            entities: Vec::new(),
            entity_classes: Vec::new(),
            statistics: BspStatistics {
                compressed_lump_count,
                ..Default::default()
            },
            mesh: BspMesh::default(),
            collision_brushes: Vec::new(),
            static_props: Vec::new(),
            warnings,
        };

        map.parse_entities(bytes)?;
        map.parse_static_props(bytes);
        map.parse_collision(bytes)?;
        map.parse_geometry(bytes)?;
        map.parse_model_count(bytes)?;
        let texture_count = map.texture_names(bytes)?.len();
        map.statistics.texture_count = texture_count;

        if version == 21 {
            map.warnings.push("BSP v21 может содержать игровые расширения, которые пока не участвуют в построении меша.".to_owned());
        }
        if compressed_lump_count > 0 {
            map.warnings.push(format!("Обнаружено LZMA-сжатых lumps: {compressed_lump_count}. Используемые блоки распаковываются при чтении."));
        }

        Ok(map)
    }

    pub fn lump_data<'a>(&self, bytes: &'a [u8], index: usize) -> Result<Cow<'a, [u8]>, String> {
        let (start, length, uncompressed_size) = {
            let lump = self
                .lumps
                .get(index)
                .ok_or_else(|| format!("Индекс lump {index} вне диапазона"))?;
            (lump.offset as usize, lump.length as usize, lump.uncompressed_size as usize)
        };
        let end = start
            .checked_add(length)
            .ok_or_else(|| format!("Переполнение диапазона lump {index}"))?;
        let raw = bytes
            .get(start..end)
            .ok_or_else(|| format!("Lump {index} недоступен в исходном BSP"))?;

        if uncompressed_size == 0 {
            return Ok(Cow::Borrowed(raw));
        }

        if raw.len() < 17 || raw.get(0..4) != Some(&b"LZMA"[..]) {
            return Err(format!("Lump {index} помечен сжатым, но LZMA-заголовок повреждён"));
        }

        let actual_size = read_u32(raw, 4)? as usize;
        let compressed_size = read_u32(raw, 8)? as usize;
        if actual_size != uncompressed_size {
            return Err(format!("Размер распаковки lump {index} не совпадает с заголовком BSP"));
        }
        if actual_size > MAX_DECOMPRESSED_LUMP {
            return Err(format!("Lump {index} требует слишком много памяти для распаковки"));
        }
        let compressed_end = 17usize
            .checked_add(compressed_size)
            .ok_or_else(|| format!("Переполнение размера LZMA-блока lump {index}"))?;
        let compressed = raw
            .get(17..compressed_end)
            .ok_or_else(|| format!("LZMA-данные lump {index} обрезаны"))?;

        let mut stream = Vec::with_capacity(13 + compressed.len());
        stream.extend_from_slice(&raw[12..17]);
        stream.extend_from_slice(&(actual_size as u64).to_le_bytes());
        stream.extend_from_slice(compressed);

        let mut input = &stream[..];
        let mut output = Vec::with_capacity(actual_size);
        lzma_rs::lzma_decompress(&mut input, &mut output)
            .map_err(|error| format!("Ошибка распаковки LZMA в lump {index}: {error}"))?;
        if output.len() != actual_size {
            return Err(format!("LZMA lump {index} распакован в {} байт вместо {actual_size}", output.len()));
        }

        Ok(Cow::Owned(output))
    }

    fn parse_entities(&mut self, bytes: &[u8]) -> Result<(), String> {
        let data = self.lump_data(bytes, LUMP_ENTITIES)?;
        let source = String::from_utf8_lossy(&data);
        let tokens = tokenize_entities(&source);
        let mut cursor = 0usize;
        let mut classes = BTreeMap::<String, usize>::new();
        let mut entities = Vec::new();
        let mut sky_name = None;

        while cursor < tokens.len() {
            if tokens[cursor] != EntityToken::Open {
                cursor += 1;
                continue;
            }
            cursor += 1;
            let mut fields = BTreeMap::<String, String>::new();
            while cursor < tokens.len() && tokens[cursor] != EntityToken::Close {
                let key = match tokens.get(cursor) {
                    Some(EntityToken::Value(value)) => value.clone(),
                    _ => {
                        cursor += 1;
                        continue;
                    }
                };
                cursor += 1;
                let value = match tokens.get(cursor) {
                    Some(EntityToken::Value(value)) => value.clone(),
                    _ => break,
                };
                cursor += 1;
                fields.insert(key, value);
            }
            if cursor < tokens.len() && tokens[cursor] == EntityToken::Close {
                cursor += 1;
            }

            if let Some(classname) = fields.get("classname") {
                if classname == "worldspawn" {
                    sky_name = fields.get("skyname").map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
                }
                *classes.entry(classname.clone()).or_default() += 1;
                entities.push(BspEntity {
                    classname: classname.clone(),
                    targetname: fields.get("targetname").cloned(),
                    origin: fields.get("origin").cloned(),
                    angles: fields.get("angles").cloned(),
                    angle: fields.get("angle").cloned(),
                    model: fields.get("model").cloned(),
                    skin: fields.get("skin").and_then(|value| value.parse::<i32>().ok()),
                    scale: fields.get("modelscale").or_else(|| fields.get("scale")).and_then(|value| value.parse::<f32>().ok()).filter(|value| value.is_finite() && *value > 0.0),
                });
            }
        }

        self.statistics.entity_count = entities.len();
        self.sky_name = sky_name;
        self.entity_classes = classes.into_iter().collect();
        self.entities = entities;
        Ok(())
    }


    fn parse_static_props(&mut self, bytes: &[u8]) {
        let game_lump = match self.lump_data(bytes, LUMP_GAME_LUMP) {
            Ok(data) => data,
            Err(error) => {
                self.warnings.push(format!("Не удалось прочитать game lump: {error}"));
                return;
            }
        };
        if game_lump.len() < 4 {
            return;
        }
        let count = match read_i32(&game_lump, 0) {
            Ok(value) if (0..=4096).contains(&value) => value as usize,
            _ => {
                self.warnings.push("Заголовок game lump повреждён.".to_owned());
                return;
            }
        };
        let directory_end = match 4usize.checked_add(count.saturating_mul(16)) {
            Some(value) if value <= game_lump.len() => value,
            _ => {
                self.warnings.push("Таблица game lump выходит за пределы данных.".to_owned());
                return;
            }
        };
        let mut static_data: Option<(usize, usize, u16, u16)> = None;
        for index in 0..count {
            let entry = 4 + index * 16;
            let id = match read_u32(&game_lump, entry) { Ok(value) => value, Err(_) => continue };
            if id != u32::from_le_bytes(*b"sprp") {
                continue;
            }
            let flags = read_u16(&game_lump, entry + 4).unwrap_or(0);
            let version = read_u16(&game_lump, entry + 6).unwrap_or(0);
            let offset = read_u32(&game_lump, entry + 8).unwrap_or(0) as usize;
            let length = read_u32(&game_lump, entry + 12).unwrap_or(0) as usize;
            static_data = Some((offset, length, version, flags));
            break;
        }
        let Some((offset, length, version, flags)) = static_data else { return; };
        if flags & 1 != 0 {
            self.warnings.push("Static prop game lump сжат. Его содержимое пока пропущено.".to_owned());
            return;
        }
        let end = match offset.checked_add(length) {
            Some(value) if value <= bytes.len() => value,
            _ => {
                self.warnings.push("Static prop game lump выходит за пределы BSP.".to_owned());
                return;
            }
        };
        let data = &bytes[offset..end];
        let mut cursor = 0usize;
        let dict_count = match read_i32(data, cursor) {
            Ok(value) if (0..=65535).contains(&value) => value as usize,
            _ => { self.warnings.push("Некорректный счётчик словаря static props.".to_owned()); return; }
        };
        cursor += 4;
        let dict_bytes = match dict_count.checked_mul(128) {
            Some(value) => value,
            None => { self.warnings.push("Переполнение размера словаря static props.".to_owned()); return; }
        };
        let Some(dict_slice) = data.get(cursor..cursor.saturating_add(dict_bytes)) else {
            self.warnings.push("Словарь static props обрезан.".to_owned());
            return;
        };
        let models = dict_slice.chunks_exact(128).map(|name| {
            let end = name.iter().position(|byte| *byte == 0).unwrap_or(name.len());
            String::from_utf8_lossy(&name[..end]).trim().replace('\\', "/")
        }).collect::<Vec<_>>();
        cursor += dict_bytes;
        let leaf_count = match read_i32(data, cursor) {
            Ok(value) if (0..=4_000_000).contains(&value) => value as usize,
            _ => { self.warnings.push("Некорректный счётчик листьев static props.".to_owned()); return; }
        };
        cursor += 4;
        let leaf_bytes = match leaf_count.checked_mul(2) {
            Some(value) => value,
            None => { self.warnings.push("Переполнение таблицы листьев static props.".to_owned()); return; }
        };
        if cursor.checked_add(leaf_bytes).map_or(true, |value| value > data.len()) {
            self.warnings.push("Таблица листьев static props обрезана.".to_owned());
            return;
        }
        cursor += leaf_bytes;
        let prop_count = match read_i32(data, cursor) {
            Ok(value) if (0..=1_000_000).contains(&value) => value as usize,
            _ => { self.warnings.push("Некорректный счётчик static props.".to_owned()); return; }
        };
        cursor += 4;
        if prop_count == 0 { return; }
        let remaining = data.len().saturating_sub(cursor);
        if remaining % prop_count != 0 {
            self.warnings.push(format!("Размер записей static props не совпадает с количеством элементов (версия {version})."));
            return;
        }
        let record_size = remaining / prop_count;
        if record_size < 56 || record_size > 256 {
            self.warnings.push(format!("Неизвестный размер static prop записи: {record_size} байт (версия {version})."));
            return;
        }
        let mut props = Vec::with_capacity(prop_count.min(100_000));
        for index in 0..prop_count {
            let base = cursor + index * record_size;
            let model_index = read_u16(data, base + 24).unwrap_or(u16::MAX) as usize;
            let Some(model) = models.get(model_index) else { continue; };
            if model.is_empty() || !model.to_ascii_lowercase().ends_with(".mdl") { continue; }
            let origin = [
                read_f32(data, base).unwrap_or(0.0),
                read_f32(data, base + 4).unwrap_or(0.0),
                read_f32(data, base + 8).unwrap_or(0.0),
            ];
            let angles = [
                read_f32(data, base + 12).unwrap_or(0.0),
                read_f32(data, base + 16).unwrap_or(0.0),
                read_f32(data, base + 20).unwrap_or(0.0),
            ];
            if !origin.iter().chain(angles.iter()).all(|value| value.is_finite()) { continue; }
            let scale = if version >= 11 && record_size >= 4 {
                read_f32(data, base + record_size - 4).unwrap_or(1.0)
            } else { 1.0 };
            props.push(BspModelInstance {
                model: model.clone(),
                origin,
                angles,
                skin: read_i32(data, base + 32).unwrap_or(0).max(0) as usize,
                scale: if scale.is_finite() { scale.clamp(0.01, 100.0) } else { 1.0 },
            });
        }
        self.statistics.static_prop_count = props.len();
        self.static_props = props;
        if version > 11 {
            self.warnings.push(format!("Версия static props {version} новее поддерживаемой схемы. Базовые поля прочитаны по структуре Source 1."));
        }
        let _ = directory_end;
    }


    fn parse_collision(&mut self, bytes: &[u8]) -> Result<(), String> {
        let plane_data = self.lump_data(bytes, LUMP_PLANES)?;
        let planes = plane_data.chunks_exact(PLANE_SIZE).map(|chunk| {
            let normal = [
                read_f32(chunk, 0).unwrap_or(0.0),
                read_f32(chunk, 4).unwrap_or(0.0),
                read_f32(chunk, 8).unwrap_or(0.0),
            ];
            let distance = read_f32(chunk, 12).unwrap_or(0.0);
            let length = dot3(normal, normal).sqrt();
            if length > 0.0001 && length.is_finite() && distance.is_finite() {
                BspCollisionPlane {
                    normal: [normal[0] / length, normal[1] / length, normal[2] / length],
                    distance: distance / length,
                }
            } else {
                BspCollisionPlane {
                    normal: [0.0, 0.0, 1.0],
                    distance: f32::MAX,
                }
            }
        }).collect::<Vec<_>>();

        let side_data = self.lump_data(bytes, LUMP_BRUSHSIDES)?;
        let sides = side_data.chunks_exact(BRUSHSIDE_SIZE)
            .map(|chunk| read_u16(chunk, 0).unwrap_or(u16::MAX) as usize)
            .collect::<Vec<_>>();

        let brush_data = self.lump_data(bytes, LUMP_BRUSHES)?;
        let brush_count = brush_data.len() / BRUSH_SIZE;
        let leaf_data = self.lump_data(bytes, LUMP_LEAVES)?;
        let leaf_brush_data = self.lump_data(bytes, LUMP_LEAF_BRUSHES)?;
        let node_data = self.lump_data(bytes, LUMP_NODES)?;
        let model_data = self.lump_data(bytes, LUMP_MODELS)?;
        let leaf_version = self.lumps.get(LUMP_LEAVES).map(|lump| lump.version).unwrap_or(1);
        let leaf_size = match leaf_version {
            0 => LEAF_VERSION_0_SIZE,
            1 => LEAF_VERSION_1_SIZE,
            _ if leaf_data.len() % LEAF_VERSION_1_SIZE == 0 => LEAF_VERSION_1_SIZE,
            _ => LEAF_VERSION_0_SIZE,
        };
        let leaf_count = leaf_data.len() / leaf_size;
        let mut world_leaf_indices = BTreeSet::<usize>::new();
        let mut tree_valid = false;

        if model_data.len() >= MODEL_SIZE && node_data.len() % NODE_SIZE == 0 && !leaf_data.is_empty() {
            let headnode = read_i32(&model_data, 36)?;
            let node_count = node_data.len() / NODE_SIZE;
            let mut pending = vec![headnode];
            let mut visited_nodes = BTreeSet::<usize>::new();
            let mut visited_leaves = BTreeSet::<usize>::new();
            let mut valid = true;
            let mut steps = 0usize;
            let max_steps = node_count.saturating_add(leaf_count).saturating_mul(2).max(1);

            while let Some(child) = pending.pop() {
                steps += 1;
                if steps > max_steps {
                    valid = false;
                    break;
                }
                if child < 0 {
                    let Some(leaf_index) = child.checked_neg().and_then(|value| value.checked_sub(1)) else {
                        valid = false;
                        break;
                    };
                    let leaf_index = leaf_index as usize;
                    if leaf_index >= leaf_count {
                        valid = false;
                        break;
                    }
                    visited_leaves.insert(leaf_index);
                } else {
                    let node_index = child as usize;
                    if node_index >= node_count {
                        valid = false;
                        break;
                    }
                    if !visited_nodes.insert(node_index) {
                        continue;
                    }
                    let start = node_index * NODE_SIZE;
                    let node = &node_data[start..start + NODE_SIZE];
                    pending.push(read_i32(node, 4)?);
                    pending.push(read_i32(node, 8)?);
                }
            }

            if valid && !visited_leaves.is_empty() {
                world_leaf_indices = visited_leaves;
                tree_valid = true;
            }
        }

        if !tree_valid {
            self.warnings.push("Не удалось пройти BSP-дерево мировой модели. Для коллизий использован запасной список листьев.".to_owned());
            world_leaf_indices.extend(0..leaf_count);
        }

        if leaf_data.len() % leaf_size != 0 {
            self.warnings.push(format!("Lump Leaves имеет размер {}, который не делится на размер записи {leaf_size}.", leaf_data.len()));
        }
        if leaf_brush_data.len() % 2 != 0 {
            self.warnings.push("Lump Leaf brushes содержит неполную запись в конце.".to_owned());
        }

        let mut world_brush_indices = BTreeSet::<usize>::new();
        for leaf_index in world_leaf_indices {
            let start = leaf_index * leaf_size;
            let Some(leaf) = leaf_data.get(start..start + leaf_size) else {
                continue;
            };
            let first = read_u16(leaf, 24)? as usize;
            let count = read_u16(leaf, 26)? as usize;
            let Some(end) = first.checked_add(count) else {
                continue;
            };
            if end > leaf_brush_data.len() / 2 {
                continue;
            }
            for index in first..end {
                let brush_index = read_u16(&leaf_brush_data, index * 2)? as usize;
                if brush_index < brush_count {
                    world_brush_indices.insert(brush_index);
                }
            }
        }

        if !tree_valid && world_brush_indices.is_empty() && brush_count > 0 {
            world_brush_indices.extend(0..brush_count);
            self.warnings.push("Lump Leaf brushes пуст. Использован полный список Brushes.".to_owned());
        }

        let selected_brushes = world_brush_indices.into_iter().collect::<Vec<_>>();
        let parsed = selected_brushes.par_iter().map(|brush_index| {
            let chunk_start = brush_index * BRUSH_SIZE;
            let chunk = &brush_data[chunk_start..chunk_start + BRUSH_SIZE];
            let first_side = read_i32(chunk, 0).unwrap_or(-1);
            let side_count = read_i32(chunk, 4).unwrap_or(0);
            let contents = read_i32(chunk, 8).unwrap_or(0) as u32;
            if contents & 0x0001_400B == 0 || first_side < 0 || side_count < 4 || side_count > 128 {
                return (None, None);
            }
            let start = first_side as usize;
            let Some(end) = start.checked_add(side_count as usize) else {
                return (None, Some(format!("Brush {brush_index} имеет переполнение диапазона сторон.")));
            };
            let Some(brush_sides) = sides.get(start..end) else {
                return (None, Some(format!("Brush {brush_index} выходит за пределы Brush sides.")));
            };
            let mut brush_planes = Vec::with_capacity(brush_sides.len());
            for plane_index in brush_sides {
                let Some(plane) = planes.get(*plane_index).copied() else {
                    return (None, Some(format!("Brush {brush_index} ссылается на отсутствующую плоскость.")));
                };
                if plane.distance == f32::MAX {
                    return (None, Some(format!("Brush {brush_index} содержит некорректную плоскость.")));
                }
                brush_planes.push(plane);
            }
            if brush_planes.len() >= 4 {
                (Some(BspCollisionBrush { planes: brush_planes }), None)
            } else {
                (None, None)
            }
        }).collect::<Vec<_>>();

        let mut brushes = Vec::with_capacity(parsed.len());
        for (brush, warning) in parsed {
            if let Some(brush) = brush {
                brushes.push(brush);
            }
            if let Some(warning) = warning {
                self.warnings.push(warning);
            }
        }

        self.statistics.collision_brush_count = brushes.len();
        self.collision_brushes = brushes;
        Ok(())
    }

    pub fn player_start(&self) -> Option<([f32; 3], f32, f32)> {
        let entity = self.entities.iter().find(|entity| entity.classname == "info_player_start")
            .or_else(|| self.entities.iter().find(|entity| entity.classname == "info_player_deathmatch"))
            .or_else(|| self.entities.iter().find(|entity| entity.classname == "info_player_coop"))?;
        let origin = parse_vector3(entity.origin.as_deref()?)?;
        let (pitch, yaw) = if let Some(angles) = entity.angles.as_deref().and_then(parse_vector3) {
            (-angles[0], angles[1])
        } else {
            (0.0, entity.angle.as_deref().and_then(|value| value.parse::<f32>().ok()).unwrap_or(0.0))
        };
        Some((origin, pitch, yaw))
    }

    fn parse_geometry(&mut self, bytes: &[u8]) -> Result<(), String> {
        let vertex_data = self.lump_data(bytes, LUMP_VERTEXES)?;
        let mut source_vertices = Vec::with_capacity(vertex_data.len() / VERTEX_SIZE);
        if vertex_data.len() % VERTEX_SIZE != 0 {
            self.warnings.push("Lump Vertices содержит неполную запись в конце.".to_owned());
        }
        for chunk in vertex_data.chunks_exact(VERTEX_SIZE) {
            source_vertices.push([
                read_f32(chunk, 0)?,
                read_f32(chunk, 4)?,
                read_f32(chunk, 8)?,
            ]);
        }

        let edge_data = self.lump_data(bytes, LUMP_EDGES)?;
        let mut edges = Vec::with_capacity(edge_data.len() / EDGE_SIZE);
        if edge_data.len() % EDGE_SIZE != 0 {
            self.warnings.push("Lump Edges содержит неполную запись в конце.".to_owned());
        }
        for chunk in edge_data.chunks_exact(EDGE_SIZE) {
            edges.push([read_u16(chunk, 0)?, read_u16(chunk, 2)?]);
        }

        let surfedge_data = self.lump_data(bytes, LUMP_SURFEDGES)?;
        let mut surfedges = Vec::with_capacity(surfedge_data.len() / 4);
        if surfedge_data.len() % 4 != 0 {
            self.warnings.push("Lump Surface edges содержит неполную запись в конце.".to_owned());
        }
        for chunk in surfedge_data.chunks_exact(4) {
            surfedges.push(i32::from_le_bytes(chunk.try_into().unwrap()));
        }

        let texture_names = self.texture_names(bytes)?;
        let texture_data = self.lump_data(bytes, LUMP_TEXDATA)?;
        let mut texture_dimensions = Vec::with_capacity(texture_data.len() / TEXDATA_SIZE);
        for chunk in texture_data.chunks_exact(TEXDATA_SIZE) {
            let width = read_i32(chunk, 16)?.max(1) as f32;
            let height = read_i32(chunk, 20)?.max(1) as f32;
            texture_dimensions.push([width, height]);
        }

        let texinfo_data = self.lump_data(bytes, LUMP_TEXINFO)?;
        let mut mappings = Vec::with_capacity(texinfo_data.len() / TEXINFO_SIZE);
        if texinfo_data.len() % TEXINFO_SIZE != 0 {
            self.warnings.push("Lump Texinfo содержит неполную запись в конце.".to_owned());
        }
        for chunk in texinfo_data.chunks_exact(TEXINFO_SIZE) {
            let s = [
                read_f32(chunk, 0)?,
                read_f32(chunk, 4)?,
                read_f32(chunk, 8)?,
                read_f32(chunk, 12)?,
            ];
            let t = [
                read_f32(chunk, 16)?,
                read_f32(chunk, 20)?,
                read_f32(chunk, 24)?,
                read_f32(chunk, 28)?,
            ];
            let light_s = [
                read_f32(chunk, 32)?,
                read_f32(chunk, 36)?,
                read_f32(chunk, 40)?,
                read_f32(chunk, 44)?,
            ];
            let light_t = [
                read_f32(chunk, 48)?,
                read_f32(chunk, 52)?,
                read_f32(chunk, 56)?,
                read_f32(chunk, 60)?,
            ];
            let flags = read_i32(chunk, 64)? as u32;
            let texdata_index = read_i32(chunk, 68)?;
            let material = if texdata_index >= 0 {
                texture_names.get(texdata_index as usize).cloned().flatten()
            } else {
                None
            };
            let dimensions = if texdata_index >= 0 {
                texture_dimensions.get(texdata_index as usize).copied().unwrap_or([1.0, 1.0])
            } else {
                [1.0, 1.0]
            };
            mappings.push(TextureMapping {
                s,
                t,
                light_s,
                light_t,
                width: dimensions[0],
                height: dimensions[1],
                material,
                visible: flags & (0x0000_0002 | 0x0000_0004 | 0x0000_0080 | 0x0000_0200) == 0,
                receives_light: flags & 0x0000_0400 == 0,
                bump_light: flags & 0x0000_0800 != 0,
            });
        }

        let plane_data = self.lump_data(bytes, LUMP_PLANES)?;
        let mut face_planes = Vec::with_capacity(plane_data.len() / PLANE_SIZE);
        for chunk in plane_data.chunks_exact(PLANE_SIZE) {
            face_planes.push([
                read_f32(chunk, 0)?,
                read_f32(chunk, 4)?,
                read_f32(chunk, 8)?,
            ]);
        }

        let ldr_face_data = self.lump_data(bytes, LUMP_FACES)?;
        let ldr_lighting = self.lump_data(bytes, LUMP_LIGHTING)?;
        let hdr_face_data = self.lump_data(bytes, LUMP_FACES_HDR).ok();
        let hdr_lighting = self.lump_data(bytes, LUMP_LIGHTING_HDR).ok();
        let use_hdr = ldr_lighting.is_empty()
            && hdr_lighting.as_ref().is_some_and(|data| !data.is_empty())
            && hdr_face_data.as_ref().is_some_and(|data| {
                !data.is_empty()
                    && data.len() % FACE_SIZE == 0
                    && (ldr_face_data.is_empty() || data.len() == ldr_face_data.len())
            });
        let face_data = if use_hdr { hdr_face_data.unwrap() } else { ldr_face_data };
        let lighting_data = if use_hdr { hdr_lighting.unwrap() } else { ldr_lighting };
        if face_data.len() % FACE_SIZE != 0 {
            self.warnings.push("Lump Faces содержит неполную запись в конце.".to_owned());
        }
        let face_count = face_data.len() / FACE_SIZE;
        let model_data = self.lump_data(bytes, LUMP_MODELS)?;
        let (world_face_start, world_face_end) = if model_data.len() >= MODEL_SIZE {
            let first = read_i32(&model_data, 40)?;
            let count = read_i32(&model_data, 44)?;
            let end = first.checked_add(count);
            match (first >= 0, count >= 0, end) {
                (true, true, Some(end)) if end as usize <= face_count => (first as usize, end as usize),
                _ => {
                    self.warnings.push("Диапазон граней world-модели некорректен. Используется полный список Faces.".to_owned());
                    (0, face_count)
                }
            }
        } else {
            (0, face_count)
        };

        let parsed_faces = (world_face_start..world_face_end)
            .into_par_iter()
            .map(|face_index| {
                let start = face_index * FACE_SIZE;
                let planenum = read_u16(&face_data, start)? as usize;
                let side = face_data[start + 2] != 0;
                let first_edge = read_i32(&face_data, start + 4)?;
                let edge_count = read_i16(&face_data, start + 8)?;
                let texinfo_index = read_i16(&face_data, start + 10)?;
                // dface_t layout (public/bspfile.h, natural alignment, 56 bytes):
                //   planenum u16 @0, side u8 @2, onNode u8 @3, firstedge i32 @4,
                //   numedges i16 @8, texinfo i16 @10, dispinfo i16 @12,
                //   styles[4] @14, (pad @18), lightofs i32 @20, area f32 @24,
                //   m_LightmapTextureMinsInLuxels @28, m_LightmapTextureSizeInLuxels @36.
                let light_styles = [face_data[start + 14], face_data[start + 15], face_data[start + 16], face_data[start + 17]];
                let light_offset = read_i32(&face_data, start + 20)?;
                let lightmap_mins = [read_i32(&face_data, start + 28)?, read_i32(&face_data, start + 32)?];
                let lightmap_size = [read_i32(&face_data, start + 36)?, read_i32(&face_data, start + 40)?];

                if edge_count < 3 || first_edge < 0 {
                    return Ok::<_, String>(ParsedFace::empty());
                }
                let edge_count = edge_count as usize;
                if edge_count > 4096 {
                    return Ok(ParsedFace::warning(format!("Face {face_index} имеет слишком много рёбер: {edge_count}.")));
                }
                let end = (first_edge as usize)
                    .checked_add(edge_count)
                    .ok_or_else(|| format!("Переполнение диапазона surfedges в face {face_index}"))?;
                let Some(face_surfedges) = surfedges.get(first_edge as usize..end) else {
                    return Ok(ParsedFace::warning(format!("Face {face_index} ссылается за пределы Surface edges.")));
                };

                let mut polygon_indices = Vec::with_capacity(edge_count);
                let mut polygon_points = Vec::with_capacity(edge_count);
                let mut valid = true;
                let mut directed_edges = Vec::with_capacity(edge_count);

                for surfedge in face_surfedges {
                    let edge_index = surfedge.unsigned_abs() as usize;
                    let Some(edge) = edges.get(edge_index) else {
                        valid = false;
                        break;
                    };
                    let (from, to) = if *surfedge >= 0 {
                        (edge[0] as usize, edge[1] as usize)
                    } else {
                        (edge[1] as usize, edge[0] as usize)
                    };
                    let (Some(from_point), Some(_to_point)) = (source_vertices.get(from), source_vertices.get(to)) else {
                        valid = false;
                        break;
                    };
                    directed_edges.push((from, to));
                    polygon_indices.push(from);
                    polygon_points.push(*from_point);
                }

                if !valid || polygon_points.len() < 3 {
                    return Ok(ParsedFace::empty());
                }

                for edge_index in 0..directed_edges.len() {
                    let current_end = directed_edges[edge_index].1;
                    let next_start = directed_edges[(edge_index + 1) % directed_edges.len()].0;
                    if current_end != next_start {
                        return Ok(ParsedFace::warning(format!("Face {face_index} содержит несвязанные surfedges.")));
                    }
                }

                clean_polygon(&mut polygon_points, &mut polygon_indices);
                if polygon_points.len() < 3 {
                    return Ok(ParsedFace::empty());
                }

                let mut expected_normal = face_planes.get(planenum).copied().unwrap_or_else(|| polygon_normal(&polygon_points));
                if side {
                    expected_normal = [-expected_normal[0], -expected_normal[1], -expected_normal[2]];
                }
                let actual_normal = polygon_normal(&polygon_points);
                if dot3(actual_normal, expected_normal) < 0.0 {
                    polygon_points.reverse();
                    polygon_indices.reverse();
                }

                let Some(local_triangles) = triangulate_polygon(&polygon_points) else {
                    return Ok(ParsedFace::warning(format!("Face {face_index} пропущен: полигон не удалось триангулировать.")));
                };

                let mapping = if texinfo_index >= 0 {
                    mappings.get(texinfo_index as usize)
                } else {
                    None
                };
                if mapping.is_some_and(|value| !value.visible) {
                    return Ok(ParsedFace::empty());
                }
                let material = mapping.and_then(|value| value.material.clone());
                let mut vertices = Vec::with_capacity(polygon_points.len());
                let mut lightmap_coordinates = Vec::with_capacity(polygon_points.len());
                for point in &polygon_points {
                    let uv = mapping.map(|value| {
                        let u = (value.s[0] * point[0] + value.s[1] * point[1] + value.s[2] * point[2] + value.s[3]) / value.width;
                        let v = (value.t[0] * point[0] + value.t[1] * point[1] + value.t[2] * point[2] + value.t[3]) / value.height;
                        [u, v]
                    }).unwrap_or([0.0, 0.0]);
                    let light_uv = mapping.map(|value| [
                        value.light_s[0] * point[0] + value.light_s[1] * point[1] + value.light_s[2] * point[2] + value.light_s[3] - lightmap_mins[0] as f32,
                        value.light_t[0] * point[0] + value.light_t[1] * point[1] + value.light_t[2] * point[2] + value.light_t[3] - lightmap_mins[1] as f32,
                    ]).unwrap_or([0.0, 0.0]);
                    lightmap_coordinates.push(light_uv);
                    // Sentinel for faces without a usable lightmap: pack_face_lightmaps
                    // overwrites it with atlas coordinates for every packed face, and the
                    // shader treats (-1, -1) as fullbright instead of sampling the atlas.
                    vertices.push(BspVertex { position: *point, uv, light_uv: [-1.0, -1.0] });
                }
                let lightmap = mapping
                    .filter(|value| value.receives_light)
                    .and_then(|value| build_face_lightmap(
                        &lighting_data,
                        light_offset,
                        light_styles,
                        lightmap_size,
                        lightmap_coordinates,
                        value.bump_light,
                    ));
                let indices = local_triangles
                    .into_iter()
                    .flat_map(|triangle| triangle.map(|index| index as u32))
                    .collect::<Vec<_>>();

                Ok(ParsedFace {
                    vertices,
                    indices,
                    material,
                    lightmap,
                    warning: None,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;

        let mut parsed_faces = parsed_faces;
        self.statistics.lightmapped_face_count = parsed_faces.iter().filter(|face| face.lightmap.is_some()).count();
        let lightmap = pack_face_lightmaps(&mut parsed_faces);
        let mut mesh = BspMesh::default();
        mesh.lightmap = Some(lightmap);
        let mut rendered_face_count = 0usize;
        for parsed in parsed_faces {
            if let Some(warning) = parsed.warning {
                self.warnings.push(warning);
            }
            if parsed.indices.is_empty() || parsed.vertices.len() < 3 {
                continue;
            }
            let first_index = mesh.indices.len() as u32;
            let base_vertex = mesh.vertices.len() as u32;
            mesh.vertices.extend(parsed.vertices);
            mesh.indices.extend(parsed.indices.into_iter().map(|index| base_vertex + index));
            mesh.surfaces.push(BspSurface {
                first_index,
                index_count: (mesh.indices.len() as u32) - first_index,
                material: parsed.material,
            });
            rendered_face_count += 1;
        }

        let mut bounds_set = false;
        for vertex in &mesh.vertices {
            let point = vertex.position;
            if !point.iter().all(|value| value.is_finite()) {
                continue;
            }
            if !bounds_set {
                mesh.bounds_min = point;
                mesh.bounds_max = point;
                bounds_set = true;
            } else {
                for axis in 0..3 {
                    mesh.bounds_min[axis] = mesh.bounds_min[axis].min(point[axis]);
                    mesh.bounds_max[axis] = mesh.bounds_max[axis].max(point[axis]);
                }
            }
        }

        self.statistics.vertex_count = source_vertices.len();
        self.statistics.edge_count = edges.len();
        self.statistics.surfedge_count = surfedges.len();
        self.statistics.face_count = face_count;
        self.statistics.rendered_face_count = rendered_face_count;
        self.statistics.triangle_count = mesh.indices.len() / 3;
        self.mesh = mesh;
        Ok(())
    }

    fn parse_model_count(&mut self, bytes: &[u8]) -> Result<(), String> {
        let data = self.lump_data(bytes, LUMP_MODELS)?;
        if data.len() % MODEL_SIZE != 0 {
            self.warnings.push("Lump Models содержит неполную запись в конце.".to_owned());
        }
        self.statistics.model_count = data.len() / MODEL_SIZE;
        Ok(())
    }

    fn texture_names(&self, bytes: &[u8]) -> Result<Vec<Option<String>>, String> {
        let texture_data = self.lump_data(bytes, LUMP_TEXDATA)?;
        let string_data = self.lump_data(bytes, LUMP_TEXDATA_STRING_DATA)?;
        let string_table = self.lump_data(bytes, LUMP_TEXDATA_STRING_TABLE)?;

        let table_offsets = string_table
            .chunks_exact(4)
            .map(|chunk| i32::from_le_bytes(chunk.try_into().unwrap()))
            .collect::<Vec<_>>();
        let mut names = Vec::with_capacity(texture_data.len() / TEXDATA_SIZE);

        for chunk in texture_data.chunks_exact(TEXDATA_SIZE) {
            let table_index = read_i32(chunk, 12)?;
            let name = if table_index >= 0 {
                table_offsets
                    .get(table_index as usize)
                    .and_then(|offset| (*offset >= 0).then_some(*offset as usize))
                    .and_then(|offset| read_cstring(&string_data, offset))
            } else {
                None
            };
            names.push(name);
        }

        Ok(names)
    }
}

#[derive(Clone)]
struct TextureMapping {
    s: [f32; 4],
    t: [f32; 4],
    light_s: [f32; 4],
    light_t: [f32; 4],
    width: f32,
    height: f32,
    material: Option<String>,
    visible: bool,
    receives_light: bool,
    bump_light: bool,
}

struct ParsedFace {
    vertices: Vec<BspVertex>,
    indices: Vec<u32>,
    material: Option<String>,
    lightmap: Option<ParsedLightmap>,
    warning: Option<String>,
}

struct ParsedLightmap {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    coordinates: Vec<[f32; 2]>,
    atlas_origin: Option<(u32, u32)>,
}


fn build_face_lightmap(
    lighting: &[u8],
    light_offset: i32,
    styles: [u8; 4],
    size: [i32; 2],
    coordinates: Vec<[f32; 2]>,
    bump_light: bool,
) -> Option<ParsedLightmap> {
    if light_offset < 0 {
        return None;
    }
    let width = size[0].checked_add(1)? as u32;
    let height = size[1].checked_add(1)? as u32;
    if width == 0 || height == 0 || width > 256 || height > 256 {
        return None;
    }
    let style_count = styles.iter().take_while(|style| **style != 255).count();
    if style_count == 0 {
        return None;
    }
    let sample_count = (width as usize).checked_mul(height as usize)?;
    let plane_count = if bump_light { 4usize } else { 1usize };
    let style_stride = sample_count.checked_mul(plane_count)?.checked_mul(4)?;
    let mut style_samples = Vec::with_capacity(style_count);
    for style_index in 0..style_count {
        // Sample 0 is the ordinary lightmap. Samples 1..=3 are directional bump-light data.
        // This renderer currently has no tangent-space bump-light evaluation, so use sample 0.
        let start = (light_offset as usize)
            .checked_add(style_stride.checked_mul(style_index)?)?;
        let end = start.checked_add(sample_count.checked_mul(4)?)?;
        style_samples.push(lighting.get(start..end)?);
    }
    let mut pixels = vec![255u8; sample_count * 4];
    for sample_index in 0..sample_count {
        let mut color = [0.0f32; 3];
        for samples in &style_samples {
            let offset = sample_index * 4;
            let sample = &samples[offset..offset + 4];
            let scale = 2.0f32.powi((sample[3] as i8) as i32);
            color[0] += sample[0] as f32 * scale;
            color[1] += sample[1] as f32 * scale;
            color[2] += sample[2] as f32 * scale;
        }
        pixels[sample_index * 4] = color[0].clamp(0.0, 255.0) as u8;
        pixels[sample_index * 4 + 1] = color[1].clamp(0.0, 255.0) as u8;
        pixels[sample_index * 4 + 2] = color[2].clamp(0.0, 255.0) as u8;
        pixels[sample_index * 4 + 3] = 255;
    }
    Some(ParsedLightmap {
        width,
        height,
        pixels,
        coordinates,
        atlas_origin: None,
    })
}

fn pack_face_lightmaps(faces: &mut [ParsedFace]) -> BspLightmap {
    const ATLAS_WIDTH: u32 = 4096;
    const MAX_ATLAS_HEIGHT: u32 = 4096;
    let mut cursor_x = 1u32;
    let mut cursor_y = 1u32;
    let mut row_height = 0u32;
    let mut used_height = 2u32;

    for face in faces.iter_mut() {
        let Some(lightmap) = face.lightmap.as_mut() else {
            continue;
        };
        let expected_pixels = (lightmap.width as usize)
            .checked_mul(lightmap.height as usize)
            .and_then(|count| count.checked_mul(4));
        if lightmap.width == 0
            || lightmap.height == 0
            || expected_pixels != Some(lightmap.pixels.len())
        {
            continue;
        }

        let packed_width = lightmap.width.saturating_add(2);
        let packed_height = lightmap.height.saturating_add(2);
        if packed_width >= ATLAS_WIDTH || packed_height >= MAX_ATLAS_HEIGHT {
            continue;
        }
        if cursor_x.saturating_add(packed_width) > ATLAS_WIDTH {
            cursor_x = 1;
            cursor_y = cursor_y.saturating_add(row_height).saturating_add(1);
            row_height = 0;
        }
        if cursor_y.saturating_add(packed_height) > MAX_ATLAS_HEIGHT {
            continue;
        }
        lightmap.atlas_origin = Some((cursor_x + 1, cursor_y + 1));
        cursor_x = cursor_x.saturating_add(packed_width).saturating_add(1);
        row_height = row_height.max(packed_height);
        used_height = used_height.max(cursor_y.saturating_add(packed_height).saturating_add(1));
    }

    let atlas_height = used_height.next_power_of_two().clamp(4, MAX_ATLAS_HEIGHT);
    let mut pixels = vec![255u8; (ATLAS_WIDTH * atlas_height * 4) as usize];
    for face in faces.iter_mut() {
        let Some(lightmap) = face.lightmap.as_mut() else {
            continue;
        };
        let Some((origin_x, origin_y)) = lightmap.atlas_origin else {
            continue;
        };
        let expected_pixels = (lightmap.width as usize)
            .checked_mul(lightmap.height as usize)
            .and_then(|count| count.checked_mul(4));
        if lightmap.width == 0
            || lightmap.height == 0
            || expected_pixels != Some(lightmap.pixels.len())
        {
            continue;
        }
        for y in 0..lightmap.height {
            for x in 0..lightmap.width {
                let source = ((y * lightmap.width + x) * 4) as usize;
                let target = (((origin_y + y) * ATLAS_WIDTH + origin_x + x) * 4) as usize;
                pixels[target..target + 4].copy_from_slice(&lightmap.pixels[source..source + 4]);
            }
        }
        for x in 0..lightmap.width {
            let src_top = (x * 4) as usize;
            let dst_top = (((origin_y - 1) * ATLAS_WIDTH + origin_x + x) * 4) as usize;
            pixels[dst_top..dst_top + 4].copy_from_slice(&lightmap.pixels[src_top..src_top + 4]);
            let src_bottom = (((lightmap.height - 1) * lightmap.width + x) * 4) as usize;
            let dst_bottom = (((origin_y + lightmap.height) * ATLAS_WIDTH + origin_x + x) * 4) as usize;
            pixels[dst_bottom..dst_bottom + 4].copy_from_slice(&lightmap.pixels[src_bottom..src_bottom + 4]);
        }
        for y in 0..lightmap.height {
            let src_left = ((y * lightmap.width) * 4) as usize;
            let dst_left = (((origin_y + y) * ATLAS_WIDTH + origin_x - 1) * 4) as usize;
            pixels[dst_left..dst_left + 4].copy_from_slice(&lightmap.pixels[src_left..src_left + 4]);
            let src_right = ((y * lightmap.width + lightmap.width - 1) * 4) as usize;
            let dst_right = (((origin_y + y) * ATLAS_WIDTH + origin_x + lightmap.width) * 4) as usize;
            pixels[dst_right..dst_right + 4].copy_from_slice(&lightmap.pixels[src_right..src_right + 4]);
        }
        for (vertex, coordinate) in face.vertices.iter_mut().zip(lightmap.coordinates.iter()) {
            let coordinate_x = if coordinate[0].is_finite() { coordinate[0] } else { 0.0 };
            let coordinate_y = if coordinate[1].is_finite() { coordinate[1] } else { 0.0 };
            let local_x = coordinate_x.clamp(0.0, lightmap.width.saturating_sub(1) as f32);
            let local_y = coordinate_y.clamp(0.0, lightmap.height.saturating_sub(1) as f32);
            vertex.light_uv = [
                (origin_x as f32 + local_x + 0.5) / ATLAS_WIDTH as f32,
                (origin_y as f32 + local_y + 0.5) / atlas_height as f32,
            ];
        }
    }

    BspLightmap {
        width: ATLAS_WIDTH,
        height: atlas_height,
        pixels,
    }
}

impl ParsedFace {
    fn empty() -> Self {
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
            material: None,
            lightmap: None,
            warning: None,
        }
    }

    fn warning(message: String) -> Self {
        Self {
            warning: Some(message),
            ..Self::empty()
        }
    }
}

fn clean_polygon(points: &mut Vec<[f32; 3]>, indices: &mut Vec<usize>) {
    let mut cursor = 0usize;
    while points.len() > 2 && cursor < points.len() {
        let next = (cursor + 1) % points.len();
        if length_squared3(sub3(points[cursor], points[next])) < 0.0001 {
            points.remove(next);
            indices.remove(next);
            if next == 0 {
                cursor = 0;
            }
        } else {
            cursor += 1;
        }
    }

    let mut changed = true;
    while changed && points.len() > 3 {
        changed = false;
        for index in 0..points.len() {
            let previous = points[(index + points.len() - 1) % points.len()];
            let current = points[index];
            let next = points[(index + 1) % points.len()];
            let first = sub3(current, previous);
            let second = sub3(next, current);
            let cross = cross3(first, second);
            let scale = length_squared3(first) * length_squared3(second);
            if length_squared3(cross) <= scale * 0.000001 && dot3(first, second) >= 0.0 {
                points.remove(index);
                indices.remove(index);
                changed = true;
                break;
            }
        }
    }
}

fn polygon_normal(points: &[[f32; 3]]) -> [f32; 3] {
    let mut normal = [0.0; 3];
    if points.len() < 3 {
        return [0.0, 0.0, 1.0];
    }
    for index in 0..points.len() {
        let current = points[index];
        let next = points[(index + 1) % points.len()];
        normal[0] += (current[1] - next[1]) * (current[2] + next[2]);
        normal[1] += (current[2] - next[2]) * (current[0] + next[0]);
        normal[2] += (current[0] - next[0]) * (current[1] + next[1]);
    }
    normalize3(normal)
}

fn triangulate_polygon(points: &[[f32; 3]]) -> Option<Vec<[usize; 3]>> {
    if points.len() < 3 {
        return None;
    }
    if points.len() == 3 {
        return Some(vec![[0, 1, 2]]);
    }

    let normal = polygon_normal(points);
    let axis = if normal[0].abs() >= normal[1].abs() && normal[0].abs() >= normal[2].abs() {
        0
    } else if normal[1].abs() >= normal[2].abs() {
        1
    } else {
        2
    };
    let projected = points.iter().map(|point| match axis {
        0 => [point[1], point[2]],
        1 => [point[0], point[2]],
        _ => [point[0], point[1]],
    }).collect::<Vec<_>>();
    let area = (0..projected.len()).map(|index| {
        let a = projected[index];
        let b = projected[(index + 1) % projected.len()];
        a[0] * b[1] - b[0] * a[1]
    }).sum::<f32>() * 0.5;
    if area.abs() < 0.00001 || !area.is_finite() {
        return None;
    }
    let orientation = area.signum();
    let mut remaining = (0..points.len()).collect::<Vec<_>>();
    let mut triangles = Vec::with_capacity(points.len() - 2);
    let mut guard = points.len() * points.len();

    while remaining.len() > 3 && guard > 0 {
        guard -= 1;
        let mut clipped = false;
        for cursor in 0..remaining.len() {
            let previous = remaining[(cursor + remaining.len() - 1) % remaining.len()];
            let current = remaining[cursor];
            let next = remaining[(cursor + 1) % remaining.len()];
            let a = projected[previous];
            let b = projected[current];
            let c = projected[next];
            let turn = cross2(sub2(b, a), sub2(c, b)) * orientation;
            if turn <= 0.000001 {
                continue;
            }
            let contains_point = remaining.iter().copied().any(|candidate| {
                if candidate == previous || candidate == current || candidate == next {
                    return false;
                }
                point_in_triangle(projected[candidate], a, b, c, orientation)
            });
            if contains_point {
                continue;
            }
            triangles.push([previous, current, next]);
            remaining.remove(cursor);
            clipped = true;
            break;
        }
        if !clipped {
            return None;
        }
    }

    if remaining.len() == 3 {
        triangles.push([remaining[0], remaining[1], remaining[2]]);
        Some(triangles)
    } else {
        None
    }
}

fn point_in_triangle(point: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2], orientation: f32) -> bool {
    let ab = cross2(sub2(b, a), sub2(point, a)) * orientation;
    let bc = cross2(sub2(c, b), sub2(point, b)) * orientation;
    let ca = cross2(sub2(a, c), sub2(point, c)) * orientation;
    ab >= -0.00001 && bc >= -0.00001 && ca >= -0.00001
}

fn cross2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

fn sub2(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length_squared3(value: [f32; 3]) -> f32 {
    dot3(value, value)
}

fn normalize3(value: [f32; 3]) -> [f32; 3] {
    let length = length_squared3(value).sqrt();
    if length > 0.000001 && length.is_finite() {
        [value[0] / length, value[1] / length, value[2] / length]
    } else {
        [0.0, 0.0, 1.0]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EntityToken {
    Open,
    Close,
    Value(String),
}

fn tokenize_entities(source: &str) -> Vec<EntityToken> {
    let bytes = source.as_bytes();
    let mut cursor = 0usize;
    let mut tokens = Vec::new();

    while cursor < bytes.len() {
        match bytes[cursor] {
            b' ' | b'\t' | b'\r' | b'\n' | 0 => cursor += 1,
            b'/' if bytes.get(cursor + 1) == Some(&b'/') => {
                cursor += 2;
                while cursor < bytes.len() && bytes[cursor] != b'\n' {
                    cursor += 1;
                }
            }
            b'{' => {
                tokens.push(EntityToken::Open);
                cursor += 1;
            }
            b'}' => {
                tokens.push(EntityToken::Close);
                cursor += 1;
            }
            b'"' => {
                cursor += 1;
                let mut value = String::new();
                while cursor < bytes.len() {
                    match bytes[cursor] {
                        b'\\' if cursor + 1 < bytes.len() => {
                            cursor += 1;
                            value.push(bytes[cursor] as char);
                            cursor += 1;
                        }
                        b'"' => {
                            cursor += 1;
                            break;
                        }
                        byte => {
                            value.push(byte as char);
                            cursor += 1;
                        }
                    }
                }
                tokens.push(EntityToken::Value(value));
            }
            _ => {
                let start = cursor;
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'{'
                    && bytes[cursor] != b'}'
                {
                    cursor += 1;
                }
                tokens.push(EntityToken::Value(String::from_utf8_lossy(&bytes[start..cursor]).into_owned()));
            }
        }
    }

    tokens
}


fn parse_vector3(source: &str) -> Option<[f32; 3]> {
    let mut values = source.split_whitespace().map(str::parse::<f32>);
    let result = [values.next()?.ok()?, values.next()?.ok()?, values.next()?.ok()?];
    if result.iter().all(|value| value.is_finite()) { Some(result) } else { None }
}

fn read_cstring(data: &[u8], offset: usize) -> Option<String> {
    let tail = data.get(offset..)?;
    let end = tail.iter().position(|byte| *byte == 0)?;
    Some(String::from_utf8_lossy(&tail[..end]).into_owned())
}

fn read_i16(data: &[u8], offset: usize) -> Result<i16, String> {
    let bytes = data.get(offset..offset + 2).ok_or_else(|| "Неожиданный конец BSP-данных".to_owned())?;
    Ok(i16::from_le_bytes(bytes.try_into().unwrap()))
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = data.get(offset..offset + 2).ok_or_else(|| "Неожиданный конец BSP-данных".to_owned())?;
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
}

fn read_i32(data: &[u8], offset: usize) -> Result<i32, String> {
    let bytes = data.get(offset..offset + 4).ok_or_else(|| "Неожиданный конец BSP-данных".to_owned())?;
    Ok(i32::from_le_bytes(bytes.try_into().unwrap()))
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = data.get(offset..offset + 4).ok_or_else(|| "Неожиданный конец BSP-данных".to_owned())?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

fn read_f32(data: &[u8], offset: usize) -> Result<f32, String> {
    Ok(f32::from_bits(read_u32(data, offset)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_bsp() -> Vec<u8> {
        let mut bytes = vec![0u8; HEADER_SIZE];
        bytes[0..4].copy_from_slice(b"VBSP");
        bytes[4..8].copy_from_slice(&20i32.to_le_bytes());
        bytes[8 + HEADER_LUMPS * 16..HEADER_SIZE].copy_from_slice(&7i32.to_le_bytes());
        bytes
    }

    #[test]
    fn packs_lightmap_padding_from_local_source_edges() {
        let source_pixel = [23u8, 47, 89, 255];
        let mut faces = vec![ParsedFace {
            vertices: vec![BspVertex::default()],
            indices: Vec::new(),
            material: None,
            lightmap: Some(ParsedLightmap {
                width: 1,
                height: 1,
                pixels: source_pixel.to_vec(),
                coordinates: vec![[0.0, 0.0]],
                atlas_origin: None,
            }),
            warning: None,
        }];

        let atlas = pack_face_lightmaps(&mut faces);
        let (origin_x, origin_y) = faces[0].lightmap.as_ref().unwrap().atlas_origin.unwrap();
        let pixel_at = |x: u32, y: u32| {
            let offset = ((y * atlas.width + x) * 4) as usize;
            &atlas.pixels[offset..offset + 4]
        };

        assert_eq!(pixel_at(origin_x, origin_y), source_pixel.as_slice());
        assert_eq!(pixel_at(origin_x, origin_y - 1), source_pixel.as_slice());
        assert_eq!(pixel_at(origin_x, origin_y + 1), source_pixel.as_slice());
        assert_eq!(pixel_at(origin_x - 1, origin_y), source_pixel.as_slice());
        assert_eq!(pixel_at(origin_x + 1, origin_y), source_pixel.as_slice());
    }

    #[test]
    fn bump_lightmap_uses_regular_base_sample_until_bump_lighting_is_supported() {
        let mut lighting = Vec::new();
        lighting.extend_from_slice(&[120, 90, 60, 0]);
        lighting.extend_from_slice(&[220, 210, 200, 0]);
        lighting.extend_from_slice(&[180, 170, 160, 0]);
        lighting.extend_from_slice(&[20, 15, 10, 0]);

        let lightmap = build_face_lightmap(
            &lighting,
            0,
            [0, 255, 255, 255],
            [0, 0],
            vec![[0.0, 0.0]],
            true,
        )
        .expect("base lightmap sample should be available");

        assert_eq!(&lightmap.pixels[0..4], &[120, 90, 60, 255]);
    }

    #[test]
    fn parses_empty_source_bsp_header() {
        let map = BspMap::parse(&minimal_bsp()).unwrap();
        assert_eq!(map.version, 20);
        assert_eq!(map.revision, 7);
        assert_eq!(map.lumps.len(), HEADER_LUMPS);
    }

    /// Builds a complete (if tiny) VBSP containing one world triangle with a
    /// single-style lightmap, so the whole lightmap extraction path is covered.
    fn lightmapped_bsp() -> Vec<u8> {
        let mut lumps = std::collections::HashMap::<usize, Vec<u8>>::new();

        // LUMP_PLANES: one Z-up plane (normal, dist, type = 20 bytes).
        let mut planes = Vec::new();
        for value in [1.0f32, 0.0, 0.0, 0.0] {
            planes.extend_from_slice(&value.to_le_bytes());
        }
        planes.extend_from_slice(&0u32.to_le_bytes());
        lumps.insert(LUMP_PLANES, planes);

        // LUMP_TEXDATA: one dtexdata_t — name table id @12, width @16, height @20.
        let mut texdata = vec![0u8; TEXDATA_SIZE];
        texdata[12..16].copy_from_slice(&0i32.to_le_bytes());
        texdata[16..20].copy_from_slice(&64i32.to_le_bytes());
        texdata[20..24].copy_from_slice(&64i32.to_le_bytes());
        lumps.insert(LUMP_TEXDATA, texdata);

        // LUMP_VERTEXES: triangle (0,0,0) (64,0,0) (0,64,0).
        let mut vertices = Vec::new();
        for point in [[0.0f32, 0.0, 0.0], [64.0, 0.0, 0.0], [0.0, 64.0, 0.0]] {
            for value in point {
                vertices.extend_from_slice(&value.to_le_bytes());
            }
        }
        lumps.insert(LUMP_VERTEXES, vertices);

        // LUMP_TEXINFO: s = (1,0,0,0) @0, t = (0,1,0,0) @16, lightmap s/t match,
        // flags = 0 (visible, receives light), texdata index = 0.
        let mut texinfo = vec![0u8; TEXINFO_SIZE];
        texinfo[0..4].copy_from_slice(&1.0f32.to_le_bytes());
        texinfo[20..24].copy_from_slice(&1.0f32.to_le_bytes());
        texinfo[32..36].copy_from_slice(&1.0f32.to_le_bytes());
        texinfo[52..56].copy_from_slice(&1.0f32.to_le_bytes());
        lumps.insert(LUMP_TEXINFO, texinfo);

        // LUMP_FACES: single face covering the whole triangle. The styles array
        // sits at byte 14 of dface_t; reading it anywhere else reports zero
        // styles and silently drops the lightmap (the regression this guards).
        let mut face = vec![0u8; FACE_SIZE];
        face[8..10].copy_from_slice(&3i16.to_le_bytes()); // numedges
        face[14] = 0; // styles[0]
        face[15] = 255;
        face[16] = 255;
        face[17] = 255;
        // lightofs @20 = 0, lightmap mins @28 = (0,0), size @36 = (0,0) -> 1x1 luxel.
        lumps.insert(LUMP_FACES, face);

        // LUMP_LIGHTING: one ColorRGBExp32 sample (r, g, b, exponent).
        lumps.insert(LUMP_LIGHTING, vec![200u8, 180, 160, 0]);

        // LUMP_EDGES / LUMP_SURFEDGES: three directed edges (0,1) (1,2) (2,0).
        let mut edges = Vec::new();
        for pair in [[0u16, 1], [1, 2], [2, 0]] {
            for value in pair {
                edges.extend_from_slice(&value.to_le_bytes());
            }
        }
        lumps.insert(LUMP_EDGES, edges);
        let mut surfedges = Vec::new();
        for value in 0i32..3 {
            surfedges.extend_from_slice(&value.to_le_bytes());
        }
        lumps.insert(LUMP_SURFEDGES, surfedges);

        // Texture name table + data.
        lumps.insert(LUMP_TEXDATA_STRING_DATA, b"test/texture\0".to_vec());
        lumps.insert(LUMP_TEXDATA_STRING_TABLE, 0i32.to_le_bytes().to_vec());

        // Empty entity lump (single NUL terminator).
        lumps.insert(LUMP_ENTITIES, vec![0u8]);

        let mut bytes = vec![0u8; HEADER_SIZE];
        bytes[0..4].copy_from_slice(b"VBSP");
        bytes[4..8].copy_from_slice(&20i32.to_le_bytes());
        let mut offset = HEADER_SIZE as u32;
        for index in 0..HEADER_LUMPS {
            let slot = 8 + index * 16;
            match lumps.get(&index) {
                Some(payload) if !payload.is_empty() => {
                    bytes[slot..slot + 4].copy_from_slice(&offset.to_le_bytes());
                    bytes[slot + 4..slot + 8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
                    bytes.extend_from_slice(payload);
                    offset += payload.len() as u32;
                }
                _ => {}
            }
        }
        bytes
    }

    #[test]
    fn extracts_lightmap_from_face_with_single_light_style() {
        let map = BspMap::parse(&lightmapped_bsp()).unwrap();
        assert_eq!(
            map.statistics.lightmapped_face_count, 1,
            "face with styles [0,255,255,255] must yield a lightmap"
        );
        assert_eq!(map.statistics.triangle_count, 1);

        let vertex = &map.mesh.vertices[0];
        assert!(
            vertex.light_uv[0] >= 0.0 && vertex.light_uv[1] >= 0.0,
            "packed lightmapped face must carry atlas coordinates, got {:?}",
            vertex.light_uv
        );

        // The 1x1 luxel is decoded as rgb * 2^exponent and packed at (2, 2).
        let atlas = map.mesh.lightmap.as_ref().expect("lightmap atlas");
        let packed = ((2u32 * atlas.width + 2) * 4) as usize;
        assert_eq!(&atlas.pixels[packed..packed + 3], &[200u8, 180, 160]);
    }

    #[test]
    fn rejects_non_source_bsp() {
        let mut bytes = minimal_bsp();
        bytes[0..4].copy_from_slice(b"IBSP");
        assert!(BspMap::parse(&bytes).is_err());
    }

    #[test]
    fn rejects_lump_outside_file() {
        let mut bytes = minimal_bsp();
        bytes[8..12].copy_from_slice(&5000u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&100u32.to_le_bytes());
        assert!(BspMap::parse(&bytes).is_err());
    }
}
