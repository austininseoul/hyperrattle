//! Byte-exact RIFX (`RIFX` + `Egg!` big-endian chunk tree) reader & writer,
//! plus `.aepx` XML reader & writer mapping to the exact same [`RifxChunk`] tree.

#![forbid(unsafe_code)]

/// One node in an After Effects RIFX (`RIFX` / `LIST`) chunk tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RifxChunk {
    /// Container chunk (`RIFX` or `LIST`) carrying a 4-byte `list_type` (e.g. `Egg!`, `Fold`, `Item`, `Layr`)
    /// and ordered child chunks.
    Container {
        id: [u8; 4],
        list_type: [u8; 4],
        children: Vec<RifxChunk>,
    },
    /// Leaf data chunk carrying a 4-byte tag (e.g. `head`, `nnhd`, `idta`, `cdta`, `ldta`, `utf8`)
    /// and raw big-endian binary payload.
    Leaf {
        id: [u8; 4],
        data: Vec<u8>,
    },
}

impl RifxChunk {
    pub fn container(id: [u8; 4], list_type: [u8; 4], children: Vec<RifxChunk>) -> Self {
        Self::Container { id, list_type, children }
    }

    pub fn list(list_type: [u8; 4], children: Vec<RifxChunk>) -> Self {
        Self::Container { id: *b"LIST", list_type, children }
    }

    pub fn leaf(id: [u8; 4], data: Vec<u8>) -> Self {
        Self::Leaf { id, data }
    }

    pub fn id(&self) -> [u8; 4] {
        match self {
            Self::Container { id, .. } | Self::Leaf { id, .. } => *id,
        }
    }

    pub fn list_type(&self) -> Option<[u8; 4]> {
        match self {
            Self::Container { list_type, .. } => Some(*list_type),
            Self::Leaf { .. } => None,
        }
    }

    pub fn children(&self) -> &[RifxChunk] {
        match self {
            Self::Container { children, .. } => children,
            Self::Leaf { .. } => &[],
        }
    }

    pub fn data(&self) -> Option<&[u8]> {
        match self {
            Self::Leaf { data, .. } => Some(data),
            Self::Container { .. } => None,
        }
    }

    /// Finds the first direct child leaf with matching 4-byte `id`.
    pub fn find_leaf(&self, target_id: &[u8; 4]) -> Option<&[u8]> {
        self.children().iter().find_map(|c| match c {
            Self::Leaf { id, data } if id == target_id => Some(data.as_slice()),
            _ => None,
        })
    }

    /// Finds the first direct child `LIST` container with matching 4-byte `list_type`.
    pub fn find_list(&self, target_type: &[u8; 4]) -> Option<&RifxChunk> {
        self.children().iter().find(|c| match c {
            Self::Container { list_type, .. } => list_type == target_type,
            _ => false,
        })
    }

    /// Iterates over all direct child `LIST` containers with matching 4-byte `list_type`.
    pub fn lists_of_type<'a>(&'a self, target_type: &'a [u8; 4]) -> impl Iterator<Item = &'a RifxChunk> {
        self.children().iter().filter(move |c| matches!(c, Self::Container { list_type, .. } if list_type == target_type))
    }
}

/// Parses a binary `.aep` RIFX (`RIFX` + `Egg!`) stream into a lossless [`RifxChunk`] tree.
pub fn read_rifx(bytes: &[u8]) -> Result<RifxChunk, String> {
    if bytes.len() < 12 {
        return Err("RIFX buffer shorter than 12-byte header".to_string());
    }
    if &bytes[0..4] != b"RIFX" {
        return Err("Invalid RIFX header: expected 'RIFX' magic".to_string());
    }
    let size = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if 8 + size > bytes.len() {
        return Err(format!("RIFX declared size {size} exceeds buffer length {}", bytes.len()));
    }
    if size < 4 {
        return Err("RIFX container shorter than 4-byte form type".to_string());
    }
    let list_type = [bytes[8], bytes[9], bytes[10], bytes[11]];
    let children = parse_children_depth(&bytes[12..8 + size], 0)?;
    Ok(RifxChunk::Container { id: *b"RIFX", list_type, children })
}

const MAX_AEP_NESTING_DEPTH: usize = 128;

fn parse_children_depth(slice: &[u8], depth: usize) -> Result<Vec<RifxChunk>, String> {
    if depth > MAX_AEP_NESTING_DEPTH {
        return Err(format!("RIFX nesting depth exceeded limit ({MAX_AEP_NESTING_DEPTH})"));
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= slice.len() {
        let id = [slice[pos], slice[pos + 1], slice[pos + 2], slice[pos + 3]];
        let size = u32::from_be_bytes([slice[pos + 4], slice[pos + 5], slice[pos + 6], slice[pos + 7]]) as usize;
        pos += 8;
        if pos.checked_add(size).is_none_or(|end| end > slice.len()) {
            return Err(format!(
                "Truncated RIFX chunk '{}': needs {size} bytes, only {} remaining",
                fourcc_str(id),
                slice.len() - pos
            ));
        }
        let body = &slice[pos..pos + size];
        pos += size;
        if (size & 1) == 1 && pos < slice.len() {
            pos += 1;
        }

        if &id == b"LIST" || &id == b"RIFX" {
            if body.len() < 4 {
                return Err(format!("RIFX container '{}' missing 4-byte list type", fourcc_str(id)));
            }
            let list_type = [body[0], body[1], body[2], body[3]];
            let children = parse_children_depth(&body[4..], depth + 1)?;
            out.push(RifxChunk::Container { id, list_type, children });
        } else {
            out.push(RifxChunk::Leaf { id, data: body.to_vec() });
        }
    }
    Ok(out)
}

/// Serializes a [`RifxChunk`] tree back to byte-exact big-endian RIFX bytes.
pub fn write_rifx(root: &RifxChunk) -> Vec<u8> {
    let mut out = Vec::new();
    write_chunk(root, &mut out, false);
    out
}

fn write_chunk(chunk: &RifxChunk, out: &mut Vec<u8>, pad_odd: bool) {
    match chunk {
        RifxChunk::Container { id, list_type, children } => {
            let mut body = Vec::new();
            body.extend_from_slice(list_type);
            for child in children {
                write_chunk(child, &mut body, true);
            }
            out.extend_from_slice(id);
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            out.extend_from_slice(&body);
            if pad_odd && (body.len() & 1) == 1 {
                out.push(0);
            }
        }
        RifxChunk::Leaf { id, data } => {
            out.extend_from_slice(id);
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(data);
            if pad_odd && (data.len() & 1) == 1 {
                out.push(0);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// `.aepx` XML <-> RifxChunk Tree Mapping
// ---------------------------------------------------------------------------

/// Reads an After Effects `.aepx` XML project document into the exact same [`RifxChunk`] tree
/// produced by [`read_rifx`].
pub fn read_aepx(xml: &str) -> Result<RifxChunk, String> {
    let mut parser = AepxParser { src: xml.as_bytes(), pos: 0 };
    parser.skip_prolog();
    let root = parser.parse_element()?.ok_or("Empty .aepx XML document")?;
    // Normalize top-level <AfterEffectsProject> into RIFX/Egg! container
    match root {
        RifxChunk::Container { children, .. } => Ok(RifxChunk::Container { id: *b"RIFX", list_type: *b"Egg!", children }),
        other => Ok(RifxChunk::Container { id: *b"RIFX", list_type: *b"Egg!", children: vec![other] }),
    }
}

/// Serializes a [`RifxChunk`] tree to `.aepx` XML (useful for clean-room interchange and round-trip tests).
pub fn write_aepx(root: &RifxChunk) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<AfterEffectsProject>\n");
    for child in root.children() {
        write_aepx_node(child, 1, &mut out);
    }
    out.push_str("</AfterEffectsProject>\n");
    out
}

fn write_aepx_node(chunk: &RifxChunk, indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    match chunk {
        RifxChunk::Container { list_type, children, .. } => {
            let tag = xml_tag_for_fourcc(*list_type);
            out.push_str(&format!("{pad}<{tag} listType=\"{}\">\n", xml_escape(&fourcc_str(*list_type))));
            for c in children {
                write_aepx_node(c, indent + 1, out);
            }
            out.push_str(&format!("{pad}</{tag}>\n"));
        }
        RifxChunk::Leaf { id, data } => {
            let tag = xml_tag_for_fourcc(*id);
            if id == b"utf8" || id == b"Utf8" || id == b"strn" {
                let text = String::from_utf8_lossy(data);
                out.push_str(&format!("{pad}<{tag} chunkId=\"{}\">{}</{tag}>\n", xml_escape(&fourcc_str(*id)), xml_escape(&text)));
            } else {
                let hex = bytes_to_hex(data);
                out.push_str(&format!("{pad}<{tag} chunkId=\"{}\" bdata=\"{hex}\"/>\n", xml_escape(&fourcc_str(*id))));
            }
        }
    }
}

struct AepxParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> AepxParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn skip_prolog(&mut self) {
        loop {
            self.skip_ws();
            if self.starts_with(b"<?") {
                if let Some(end) = self.find_bytes(b"?>") {
                    self.pos = end + 2;
                    continue;
                }
            } else if self.starts_with(b"<!--") {
                if let Some(end) = self.find_bytes(b"-->") {
                    self.pos = end + 3;
                    continue;
                }
            }
            break;
        }
    }

    fn starts_with(&self, pat: &[u8]) -> bool {
        self.src[self.pos..].starts_with(pat)
    }

    fn find_bytes(&self, pat: &[u8]) -> Option<usize> {
        self.src[self.pos..].windows(pat.len()).position(|w| w == pat).map(|off| self.pos + off)
    }

    fn parse_element(&mut self) -> Result<Option<RifxChunk>, String> {
        self.parse_element_depth(0)
    }

    fn parse_element_depth(&mut self, depth: usize) -> Result<Option<RifxChunk>, String> {
        if depth > MAX_AEP_NESTING_DEPTH {
            return Err(format!("AEPX XML nesting depth exceeded limit ({MAX_AEP_NESTING_DEPTH})"));
        }
        self.skip_prolog();
        if self.pos >= self.src.len() || self.src[self.pos] != b'<' || self.starts_with(b"</") {
            return Ok(None);
        }
        self.pos += 1; // consume '<'
        let tag_start = self.pos;
        while self.pos < self.src.len()
            && !self.src[self.pos].is_ascii_whitespace()
            && self.src[self.pos] != b'>'
            && self.src[self.pos] != b'/'
        {
            self.pos += 1;
        }
        let tag = std::str::from_utf8(&self.src[tag_start..self.pos]).unwrap_or("").to_string();

        // Parse attributes
        let mut attrs: Vec<(String, String)> = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() || self.src[self.pos] == b'>' || self.starts_with(b"/>") {
                break;
            }
            let k_start = self.pos;
            while self.pos < self.src.len()
                && self.src[self.pos] != b'='
                && !self.src[self.pos].is_ascii_whitespace()
                && self.src[self.pos] != b'>'
            {
                self.pos += 1;
            }
            let key = std::str::from_utf8(&self.src[k_start..self.pos]).unwrap_or("").to_string();
            self.skip_ws();
            let mut val = String::new();
            if self.pos < self.src.len() && self.src[self.pos] == b'=' {
                self.pos += 1;
                self.skip_ws();
                if self.pos < self.src.len() && (self.src[self.pos] == b'"' || self.src[self.pos] == b'\'') {
                    let q = self.src[self.pos];
                    self.pos += 1;
                    let v_start = self.pos;
                    while self.pos < self.src.len() && self.src[self.pos] != q {
                        self.pos += 1;
                    }
                    val = xml_unescape(std::str::from_utf8(&self.src[v_start..self.pos]).unwrap_or(""));
                    if self.pos < self.src.len() {
                        self.pos += 1;
                    }
                }
            }
            attrs.push((key, val));
        }

        let self_closing = if self.starts_with(b"/>") {
            self.pos += 2;
            true
        } else if self.pos < self.src.len() && self.src[self.pos] == b'>' {
            self.pos += 1;
            false
        } else {
            return Err(format!("Malformed XML opening tag <{tag}>"));
        };

        let attr_val = |k: &str| attrs.iter().find(|(ak, _)| ak == k).map(|(_, v)| v.as_str());
        let bdata = attr_val("bdata");
        let list_type_attr = attr_val("listType");
        let chunk_id_attr = attr_val("chunkId");

        if self_closing {
            if let Some(hex) = bdata {
                let id = str_to_fourcc(chunk_id_attr.unwrap_or(&tag));
                return Ok(Some(RifxChunk::Leaf { id, data: hex_to_bytes(hex)? }));
            }
            if let Some(lt) = list_type_attr {
                return Ok(Some(RifxChunk::list(str_to_fourcc(lt), Vec::new())));
            }
            return Ok(Some(RifxChunk::Leaf { id: str_to_fourcc(chunk_id_attr.unwrap_or(&tag)), data: Vec::new() }));
        }

        // Parse inner text or child elements until </tag>
        let mut children = Vec::new();
        let mut text_buf = String::new();
        loop {
            let text_start = self.pos;
            while self.pos < self.src.len() && self.src[self.pos] != b'<' {
                self.pos += 1;
            }
            if self.pos > text_start {
                let chunk_txt = std::str::from_utf8(&self.src[text_start..self.pos]).unwrap_or("");
                text_buf.push_str(chunk_txt);
            }
            if self.pos >= self.src.len() {
                break;
            }
            if self.starts_with(b"</") {
                if let Some(gt) = self.find_bytes(b">") {
                    self.pos = gt + 1;
                }
                break;
            }
            if self.starts_with(b"<!--") {
                if let Some(end) = self.find_bytes(b"-->") {
                    self.pos = end + 3;
                    continue;
                }
            }
            if let Some(child) = self.parse_element_depth(depth + 1)? {
                children.push(child);
            } else {
                break;
            }
        }

        if let Some(hex) = bdata {
            let id = str_to_fourcc(chunk_id_attr.unwrap_or(&tag));
            return Ok(Some(RifxChunk::Leaf { id, data: hex_to_bytes(hex)? }));
        }
        if !children.is_empty() || list_type_attr.is_some() || tag == "AfterEffectsProject" {
            let lt = str_to_fourcc(list_type_attr.unwrap_or(&tag));
            return Ok(Some(RifxChunk::list(lt, children)));
        }

        let id = if tag == "string" {
            *b"utf8"
        } else {
            str_to_fourcc(chunk_id_attr.unwrap_or(&tag))
        };
        let unescaped = xml_unescape(&text_buf);
        Ok(Some(RifxChunk::Leaf { id, data: unescaped.into_bytes() }))
    }
}

pub fn fourcc_str(f: [u8; 4]) -> String {
    String::from_utf8_lossy(&f).into_owned()
}

fn str_to_fourcc(s: &str) -> [u8; 4] {
    let mut out = [b' '; 4];
    let bytes = s.as_bytes();
    for i in 0..bytes.len().min(4) {
        out[i] = bytes[i];
    }
    out
}

fn xml_tag_for_fourcc(f: [u8; 4]) -> String {
    let raw: String = f
        .iter()
        .map(|&b| {
            let c = b as char;
            if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }
        })
        .collect();
    if raw.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        raw
    } else {
        format!("c_{raw}")
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

fn hex_to_bytes(hex: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = hex.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(2) {
        return Err("Odd-length hex bdata in .aepx".to_string());
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.chunks_exact(2) {
        let s = std::str::from_utf8(pair).map_err(|_| "Invalid UTF-8 in hex bdata")?;
        let val = u8::from_str_radix(s, 16).map_err(|e| format!("Invalid hex byte '{s}': {e}"))?;
        out.push(val);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rifx_byte_exact_roundtrip_with_odd_padding() {
        let tree = RifxChunk::container(
            *b"RIFX",
            *b"Egg!",
            vec![
                RifxChunk::leaf(*b"head", vec![1, 2, 3]), // odd length -> 1 pad byte
                RifxChunk::list(
                    *b"Fold",
                    vec![
                        RifxChunk::leaf(*b"utf8", b"Hello".to_vec()), // odd length
                        RifxChunk::leaf(*b"cdta", vec![0, 1, 2, 3, 4, 5]),
                    ],
                ),
            ],
        );
        let bytes1 = write_rifx(&tree);
        assert_eq!(&bytes1[0..4], b"RIFX");
        assert_eq!(&bytes1[8..12], b"Egg!");
        let parsed = read_rifx(&bytes1).unwrap();
        assert_eq!(parsed, tree);
        let bytes2 = write_rifx(&parsed);
        assert_eq!(bytes1, bytes2);

        // .aepx XML roundtrip into identical RifxChunk tree
        let xml = write_aepx(&tree);
        let from_xml = read_aepx(&xml).unwrap();
        assert_eq!(from_xml, tree);
    }
}
