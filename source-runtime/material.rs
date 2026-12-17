use crate::mount::MountedFileSystem;

#[derive(Clone, Debug)]
pub struct TextureImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub fn load_material(filesystem: &MountedFileSystem, material: &str) -> Result<TextureImage, String> {
    let material_path = normalize_material_path(material);
    let vmt_path = format!("materials/{material_path}.vmt");
    let vtf_name = match filesystem.read_file(&vmt_path) {
        Ok(data) => parse_base_texture(&String::from_utf8_lossy(&data))
            .unwrap_or_else(|| material_path.clone()),
        Err(_) => material_path.clone(),
    };
    let vtf_path = format!("materials/{}.vtf", normalize_material_path(&vtf_name));
    let data = filesystem.read_file(&vtf_path)?;
    decode_vtf(&data)
}

pub fn fallback_texture() -> TextureImage {
    let width = 64u32;
    let height = 64u32;
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let checker = ((x / 8) + (y / 8)) % 2 == 0;
            let color = if checker { [190, 35, 185, 255] } else { [35, 35, 42, 255] };
            let offset = ((y * width + x) * 4) as usize;
            pixels[offset..offset + 4].copy_from_slice(&color);
        }
    }
    TextureImage { width, height, pixels }
}

fn normalize_material_path(value: &str) -> String {
    let mut path = value.trim().replace('\\', "/");
    if path.to_ascii_lowercase().starts_with("materials/") {
        path = path[10..].to_owned();
    }
    if path.to_ascii_lowercase().ends_with(".vmt") || path.to_ascii_lowercase().ends_with(".vtf") {
        path.truncate(path.len().saturating_sub(4));
    }
    path.trim_matches('/').to_ascii_lowercase()
}

fn parse_base_texture(source: &str) -> Option<String> {
    let tokens = tokenize_vmt(source);
    for pair in tokens.windows(2) {
        if pair[0].eq_ignore_ascii_case("$basetexture") {
            let value = pair[1].trim_matches('"');
            if !value.is_empty() && !value.starts_with('$') && value != "{" && value != "}" {
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn tokenize_vmt(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut cursor = 0usize;
    let mut tokens = Vec::new();
    while cursor < bytes.len() {
        match bytes[cursor] {
            b' ' | b'\t' | b'\r' | b'\n' => cursor += 1,
            b'/' if bytes.get(cursor + 1) == Some(&b'/') => {
                cursor += 2;
                while cursor < bytes.len() && bytes[cursor] != b'\n' {
                    cursor += 1;
                }
            }
            b'{' | b'}' => {
                tokens.push((bytes[cursor] as char).to_string());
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
                        value_byte => {
                            value.push(value_byte as char);
                            cursor += 1;
                        }
                    }
                }
                tokens.push(value);
            }
            _ => {
                let start = cursor;
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'{'
                    && bytes[cursor] != b'}'
                {
                    if bytes[cursor] == b'/' && bytes.get(cursor + 1) == Some(&b'/') {
                        break;
                    }
                    cursor += 1;
                }
                if start != cursor {
                    tokens.push(String::from_utf8_lossy(&bytes[start..cursor]).into_owned());
                } else {
                    cursor += 1;
                }
            }
        }
    }
    tokens
}

fn decode_vtf(data: &[u8]) -> Result<TextureImage, String> {
    if data.len() < 64 || data.get(0..4) != Some(&b"VTF\0"[..]) {
        return Err("Неверная сигнатура VTF".to_owned());
    }
    let major = read_u32(data, 4)?;
    let minor = read_u32(data, 8)?;
    if major != 7 {
        return Err(format!("VTF версии {major}.{minor} не поддерживается"));
    }
    let header_size = read_u32(data, 12)? as usize;
    let width = read_u16(data, 16)? as u32;
    let height = read_u16(data, 18)? as u32;
    let flags = read_u32(data, 20)?;
    let frame_count = read_u16(data, 24)?.max(1) as u32;
    let image_format = read_u32(data, 52)?;
    let mip_count = data[56].max(1).min(16) as u32;
    let low_format = read_u32(data, 57)?;
    let low_width = data[61] as u32;
    let low_height = data[62] as u32;
    let depth = if minor >= 2 { read_u16(data, 63)?.max(1) as u32 } else { 1 };
    if width == 0 || height == 0 || width > 16384 || height > 16384 || width.saturating_mul(height) > 67_108_864 {
        return Err("Некорректный размер VTF".to_owned());
    }
    if header_size > data.len() {
        return Err("Заголовок VTF выходит за пределы файла".to_owned());
    }

    let image_offset = if minor >= 3 {
        let resource_count = read_u32(data, 68)?.min(64) as usize;
        let resource_start = 80usize;
        let resource_end = resource_start.checked_add(resource_count.checked_mul(8).ok_or_else(|| "Переполнение таблицы VTF".to_owned())?)
            .ok_or_else(|| "Переполнение таблицы VTF".to_owned())?;
        let resources = data.get(resource_start..resource_end).ok_or_else(|| "Таблица ресурсов VTF обрезана".to_owned())?;
        let mut found = None;
        for entry in resources.chunks_exact(8) {
            if entry[0..3] == [0x30, 0, 0] {
                found = Some(read_u32(entry, 4)? as usize);
                break;
            }
        }
        found.ok_or_else(|| "В VTF отсутствует ресурс изображения".to_owned())?
    } else {
        let low_size = if low_width == 0 || low_height == 0 || low_format == u32::MAX {
            0
        } else {
            image_size(low_width, low_height, 1, low_format)?
        };
        header_size.checked_add(low_size).ok_or_else(|| "Переполнение смещения изображения VTF".to_owned())?
    };

    let face_count = if flags & 0x0000_4000 != 0 { 6u32 } else { 1u32 };
    let mut mip_offset = image_offset;
    for mip in (1..mip_count).rev() {
        let mip_width = (width >> mip).max(1);
        let mip_height = (height >> mip).max(1);
        let mip_depth = (depth >> mip).max(1);
        let size = image_size(mip_width, mip_height, mip_depth, image_format)?;
        let frame_size = size.checked_mul(face_count as usize).ok_or_else(|| "Переполнение размера VTF".to_owned())?;
        let all_frames = frame_size.checked_mul(frame_count as usize).ok_or_else(|| "Переполнение размера VTF".to_owned())?;
        mip_offset = mip_offset.checked_add(all_frames).ok_or_else(|| "Переполнение смещения VTF".to_owned())?;
    }
    let required = image_size(width, height, 1, image_format)?;
    let image_data = data.get(mip_offset..mip_offset.checked_add(required).ok_or_else(|| "Переполнение диапазона VTF".to_owned())?)
        .ok_or_else(|| "Данные основного mip VTF обрезаны".to_owned())?;
    let pixels = decode_pixels(image_data, width, height, image_format)?;
    Ok(TextureImage { width, height, pixels })
}

fn image_size(width: u32, height: u32, depth: u32, format: u32) -> Result<usize, String> {
    let pixels = (width as usize).checked_mul(height as usize).and_then(|v| v.checked_mul(depth as usize))
        .ok_or_else(|| "Переполнение размера текстуры".to_owned())?;
    let size = match format {
        13 | 20 => ((width.div_ceil(4) * height.div_ceil(4)) as usize).checked_mul(8),
        14 | 15 => ((width.div_ceil(4) * height.div_ceil(4)) as usize).checked_mul(16),
        0..=1 | 11..=12 | 16 => pixels.checked_mul(4),
        2..=3 | 9..=10 => pixels.checked_mul(3),
        4 | 17..=19 | 21 => pixels.checked_mul(2),
        5 | 8 => Some(pixels),
        6 => pixels.checked_mul(2),
        7 => Some(pixels),
        _ => return Err(format!("Формат пикселей VTF {format} пока не поддерживается")),
    };
    size.ok_or_else(|| "Переполнение размера mip VTF".to_owned())
}

fn decode_pixels(data: &[u8], width: u32, height: u32, format: u32) -> Result<Vec<u8>, String> {
    let pixel_count = (width as usize).checked_mul(height as usize).ok_or_else(|| "Переполнение пикселей".to_owned())?;
    if pixel_count > 67_108_864 {
        return Err("Текстура слишком большая".to_owned());
    }
    if matches!(format, 13 | 14 | 15 | 20) {
        return decode_dxt(data, width, height, format);
    }
    let stride = match format {
        0..=1 | 11..=12 | 16 => 4,
        2..=3 | 9..=10 => 3,
        4 | 6 | 17..=19 | 21 => 2,
        5 | 7 | 8 => 1,
        _ => return Err(format!("Формат пикселей VTF {format} пока не поддерживается")),
    };
    if data.len() < pixel_count * stride {
        return Err("Данные текстуры VTF обрезаны".to_owned());
    }
    let mut output = vec![0u8; pixel_count * 4];
    for index in 0..pixel_count {
        let source = index * stride;
        let target = index * 4;
        let rgba = match format {
            0 => [data[source], data[source + 1], data[source + 2], data[source + 3]],
            1 => [data[source + 3], data[source + 2], data[source + 1], data[source]],
            2 => [data[source], data[source + 1], data[source + 2], 255],
            3 => [data[source + 2], data[source + 1], data[source], 255],
            9 => [data[source], data[source + 1], data[source + 2], if data[source] == 0 && data[source + 1] == 0 && data[source + 2] == 255 { 0 } else { 255 }],
            10 => [data[source + 2], data[source + 1], data[source], if data[source] == 255 && data[source + 1] == 0 && data[source + 2] == 0 { 0 } else { 255 }],
            4 => unpack_565(u16::from_le_bytes([data[source], data[source + 1]]), false),
            5 => [data[source], data[source], data[source], 255],
            6 => [data[source], data[source], data[source], data[source + 1]],
            8 => [255, 255, 255, data[source]],
            11 => [data[source + 1], data[source + 2], data[source + 3], data[source]],
            12 => [data[source + 2], data[source + 1], data[source], data[source + 3]],
            16 => [data[source + 2], data[source + 1], data[source], 255],
            17 => unpack_565(u16::from_le_bytes([data[source], data[source + 1]]), true),
            18 => {
                let value = u16::from_le_bytes([data[source], data[source + 1]]);
                let b = (((value >> 10) & 31) as u32 * 255 / 31) as u8;
                let g = (((value >> 5) & 31) as u32 * 255 / 31) as u8;
                let r = ((value & 31) as u32 * 255 / 31) as u8;
                [r, g, b, 255]
            }
            19 => {
                let value = u16::from_le_bytes([data[source], data[source + 1]]);
                let b = ((value >> 12) & 15) as u8 * 17;
                let g = ((value >> 8) & 15) as u8 * 17;
                let r = ((value >> 4) & 15) as u8 * 17;
                let a = (value & 15) as u8 * 17;
                [r, g, b, a]
            }
            21 => {
                let value = u16::from_le_bytes([data[source], data[source + 1]]);
                let b = (((value >> 11) & 31) as u32 * 255 / 31) as u8;
                let g = (((value >> 6) & 31) as u32 * 255 / 31) as u8;
                let r = (((value >> 1) & 31) as u32 * 255 / 31) as u8;
                [r, g, b, if value & 1 != 0 { 255 } else { 0 }]
            }
            _ => return Err(format!("Формат пикселей VTF {format} не поддерживается")),
        };
        output[target..target + 4].copy_from_slice(&rgba);
    }
    Ok(output)
}

fn decode_dxt(data: &[u8], width: u32, height: u32, format: u32) -> Result<Vec<u8>, String> {
    let block_bytes = if format == 13 || format == 20 { 8 } else { 16 };
    let blocks_x = width.div_ceil(4) as usize;
    let blocks_y = height.div_ceil(4) as usize;
    let required = blocks_x.checked_mul(blocks_y).and_then(|v| v.checked_mul(block_bytes))
        .ok_or_else(|| "Переполнение DXT данных".to_owned())?;
    if data.len() < required {
        return Err("DXT данные VTF обрезаны".to_owned());
    }
    let mut output = vec![0u8; width as usize * height as usize * 4];
    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            let block_index = (by * blocks_x + bx) * block_bytes;
            let block = &data[block_index..block_index + block_bytes];
            let (alphas, color_offset) = match format {
                13 | 20 => ([255u8; 16], 0usize),
                14 => {
                    let mut a = [0u8; 16];
                    for i in 0..16 {
                        let nibble = (block[i / 2] >> ((i % 2) * 4)) & 0x0F;
                        a[i] = nibble * 17;
                    }
                    (a, 8)
                }
                15 => {
                    let mut a = [0u8; 16];
                    let a0 = block[0];
                    let a1 = block[1];
                    let mut palette = [0u8; 8];
                    palette[0] = a0;
                    palette[1] = a1;
                    if a0 > a1 {
                        for i in 1..7 {
                            palette[i + 1] = (((7 - i) as u16 * a0 as u16 + i as u16 * a1 as u16) / 7) as u8;
                        }
                    } else {
                        for i in 1..5 {
                            palette[i + 1] = (((5 - i) as u16 * a0 as u16 + i as u16 * a1 as u16) / 5) as u8;
                        }
                        palette[6] = 0;
                        palette[7] = 255;
                    }
                    let mut selectors = 0u64;
                    for i in 0..6 {
                        selectors |= (block[2 + i] as u64) << (8 * i);
                    }
                    for i in 0..16 {
                        a[i] = palette[((selectors >> (3 * i)) & 7) as usize];
                    }
                    (a, 8)
                }
                _ => return Err("Неподдерживаемый DXT формат".to_owned()),
            };
            let colors = decode_dxt_colors(&block[color_offset..color_offset + 8], format != 13 && format != 20);
            let selectors = u32::from_le_bytes(block[color_offset + 4..color_offset + 8].try_into().unwrap());
            for py in 0..4usize {
                for px in 0..4usize {
                    let x = bx * 4 + px;
                    let y = by * 4 + py;
                    if x >= width as usize || y >= height as usize {
                        continue;
                    }
                    let pixel = py * 4 + px;
                    let color_index = ((selectors >> (pixel * 2)) & 3) as usize;
                    let mut color = colors[color_index];
                    if (format == 13 || format == 20) && color_index == 3 && u16::from_le_bytes([block[0], block[1]]) <= u16::from_le_bytes([block[2], block[3]]) {
                        color[3] = 0;
                    }
                    color[3] = ((color[3] as u16 * alphas[pixel] as u16) / 255) as u8;
                    let target = (y * width as usize + x) * 4;
                    output[target..target + 4].copy_from_slice(&color);
                }
            }
        }
    }
    Ok(output)
}

fn decode_dxt_colors(block: &[u8], force_four: bool) -> [[u8; 4]; 4] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let color0 = unpack_565(c0, false);
    let color1 = unpack_565(c1, false);
    let mut colors = [[0u8; 4]; 4];
    colors[0] = color0;
    colors[1] = color1;
    if c0 > c1 || force_four {
        for channel in 0..3 {
            colors[2][channel] = ((2 * color0[channel] as u16 + color1[channel] as u16) / 3) as u8;
            colors[3][channel] = ((color0[channel] as u16 + 2 * color1[channel] as u16) / 3) as u8;
        }
        colors[2][3] = 255;
        colors[3][3] = 255;
    } else {
        for channel in 0..3 {
            colors[2][channel] = ((color0[channel] as u16 + color1[channel] as u16) / 2) as u8;
        }
        colors[2][3] = 255;
        colors[3] = [0, 0, 0, 0];
    }
    colors
}

fn unpack_565(value: u16, swap_red_blue: bool) -> [u8; 4] {
    let r = (((value >> 11) & 31) as u32 * 255 / 31) as u8;
    let g = (((value >> 5) & 63) as u32 * 255 / 63) as u8;
    let b = ((value & 31) as u32 * 255 / 31) as u8;
    if swap_red_blue { [b, g, r, 255] } else { [r, g, b, 255] }
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = data.get(offset..offset + 2).ok_or_else(|| "Заголовок VTF обрезан".to_owned())?;
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = data.get(offset..offset + 4).ok_or_else(|| "Заголовок VTF обрезан".to_owned())?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}
