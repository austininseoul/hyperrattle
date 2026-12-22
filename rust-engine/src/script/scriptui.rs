//! ScriptUI window/panel/dialog/palette tree builder, Adobe resource-string parser,
//! and serializable UI descriptors for RattleFX's Rune UI & control channel.

use serde::{Deserialize, Serialize};

/// All supported ScriptUI container and control kinds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptUiKind {
    #[default]
    Window,
    Palette,
    Dialog,
    Panel,
    Group,
    Button,
    StaticText,
    EditText,
    Slider,
    Checkbox,
    RadioButton,
    DropdownList,
    ListBox,
    ProgressBar,
    Image,
    IconButton,
    TreeView,
    TabbedPanel,
    Tab,
    Scrollbar,
    Custom,
}

impl ScriptUiKind {
    /// Parses a ScriptUI control type string (case-insensitive).
    pub fn from_type_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "window" => Self::Window,
            "palette" => Self::Palette,
            "dialog" => Self::Dialog,
            "panel" => Self::Panel,
            "group" => Self::Group,
            "button" => Self::Button,
            "statictext" => Self::StaticText,
            "edittext" => Self::EditText,
            "slider" => Self::Slider,
            "checkbox" => Self::Checkbox,
            "radiobutton" => Self::RadioButton,
            "dropdownlist" => Self::DropdownList,
            "listbox" => Self::ListBox,
            "progressbar" => Self::ProgressBar,
            "image" => Self::Image,
            "iconbutton" => Self::IconButton,
            "treeview" => Self::TreeView,
            "tabbedpanel" => Self::TabbedPanel,
            "tab" => Self::Tab,
            "scrollbar" => Self::Scrollbar,
            _ => Self::Custom,
        }
    }

    pub const fn as_type_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Palette => "palette",
            Self::Dialog => "dialog",
            Self::Panel => "panel",
            Self::Group => "group",
            Self::Button => "button",
            Self::StaticText => "statictext",
            Self::EditText => "edittext",
            Self::Slider => "slider",
            Self::Checkbox => "checkbox",
            Self::RadioButton => "radiobutton",
            Self::DropdownList => "dropdownlist",
            Self::ListBox => "listbox",
            Self::ProgressBar => "progressbar",
            Self::Image => "image",
            Self::IconButton => "iconbutton",
            Self::TreeView => "treeview",
            Self::TabbedPanel => "tabbedpanel",
            Self::Tab => "tab",
            Self::Scrollbar => "scrollbar",
            Self::Custom => "custom",
        }
    }

    pub const fn is_container(self) -> bool {
        matches!(self, Self::Window | Self::Palette | Self::Dialog | Self::Panel | Self::Group | Self::TabbedPanel | Self::Tab)
    }
}

/// ScriptUI layout orientation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptUiOrientation {
    Row,
    #[default]
    Column,
    Stack,
}

impl ScriptUiOrientation {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "row" => Self::Row,
            "stack" => Self::Stack,
            _ => Self::Column,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Row => "row",
            Self::Column => "column",
            Self::Stack => "stack",
        }
    }
}

/// ScriptUI pixel bounds `[x, y, width, height]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptUiBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl ScriptUiBounds {
    pub fn from_slice(v: &[f64]) -> Option<Self> {
        if v.len() < 4 {
            return None;
        }
        // ScriptUI bounds are [left, top, right, bottom].
        Some(Self { x: v[0], y: v[1], width: (v[2] - v[0]).max(0.0), height: (v[3] - v[1]).max(0.0) })
    }
}

/// Serializable node in a ScriptUI widget tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptUiNode {
    pub id: u64,
    pub kind: ScriptUiKind,
    pub name: Option<String>,
    pub text: String,
    pub value: f64,
    pub checked: bool,
    pub min_value: f64,
    pub max_value: f64,
    pub items: Vec<String>,
    pub selection: Option<usize>,
    pub bounds: Option<ScriptUiBounds>,
    pub preferred_size: Option<[f64; 2]>,
    pub orientation: ScriptUiOrientation,
    pub align_children: [String; 2],
    pub spacing: f64,
    pub margins: [f64; 4],
    pub enabled: bool,
    pub visible: bool,
    pub help_tip: String,
    pub has_on_click: bool,
    pub has_on_change: bool,
    pub has_on_changing: bool,
    pub has_on_resize: bool,
    pub has_on_draw: bool,
    pub children: Vec<ScriptUiNode>,
}

impl ScriptUiNode {
    pub fn new(id: u64, kind: ScriptUiKind, text: impl Into<String>) -> Self {
        let orientation = if kind == ScriptUiKind::Group { ScriptUiOrientation::Row } else { ScriptUiOrientation::Column };
        Self {
            id,
            kind,
            name: None,
            text: text.into(),
            value: 0.0,
            checked: false,
            min_value: 0.0,
            max_value: 100.0,
            items: Vec::new(),
            selection: None,
            bounds: None,
            preferred_size: None,
            orientation,
            align_children: ["center".to_string(), "center".to_string()],
            spacing: 8.0,
            margins: [10.0, 10.0, 10.0, 10.0],
            enabled: true,
            visible: true,
            help_tip: String::new(),
            has_on_click: false,
            has_on_change: false,
            has_on_changing: false,
            has_on_resize: false,
            has_on_draw: false,
            children: Vec::new(),
        }
    }

    pub fn find_by_id(&self, id: u64) -> Option<&Self> {
        if self.id == id {
            return Some(self);
        }
        for c in &self.children {
            if let Some(found) = c.find_by_id(id) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_by_id_mut(&mut self, id: u64) -> Option<&mut Self> {
        if self.id == id {
            return Some(self);
        }
        for c in &mut self.children {
            if let Some(found) = c.find_by_id_mut(id) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_named_child(&self, name: &str) -> Option<u64> {
        for c in &self.children {
            if c.name.as_deref() == Some(name) {
                return Some(c.id);
            }
        }
        None
    }
}

/// Top-level serializable descriptor of a ScriptUI window/dialog/palette/panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptUiWindowDescriptor {
    pub id: u64,
    pub window_type: String,
    pub title: String,
    pub shown: bool,
    pub closed: bool,
    pub centered: bool,
    pub resizeable: bool,
    pub root: ScriptUiNode,
}

/// Manages all ScriptUI windows created during a script session.
#[derive(Clone, Debug, Default)]
pub struct ScriptUiStore {
    windows: Vec<ScriptUiWindowDescriptor>,
    next_id: u64,
}

impl ScriptUiStore {
    pub fn new() -> Self {
        Self { windows: Vec::new(), next_id: 1 }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Creates a new top-level ScriptUI window from either a type name (`"palette"`, `"dialog"`,
    /// `"window"`, `"panel"`) or an Adobe ScriptUI resource string (`"palette { ... }"`).
    pub fn create_window(
        &mut self,
        type_or_res: &str,
        title: Option<&str>,
        bounds: Option<ScriptUiBounds>,
        resizeable: bool,
    ) -> Result<(u64, u64), String> {
        let win_id = self.alloc_id();
        let trimmed = type_or_res.trim();
        let (window_type, mut root) = if trimmed.contains('{') {
            let parsed = parse_resource_string(trimmed)?;
            let wtype = parsed.kind.as_type_str().to_string();
            let node = self.materialize_resource(&parsed);
            (wtype, node)
        } else {
            let kind = ScriptUiKind::from_type_str(trimmed);
            let wtype = kind.as_type_str().to_string();
            let root_id = self.alloc_id();
            (wtype, ScriptUiNode::new(root_id, kind, title.unwrap_or("")))
        };

        if let Some(t) = title
            && !t.is_empty()
        {
            root.text = t.to_string();
        }
        if let Some(b) = bounds {
            root.bounds = Some(b);
        }

        let root_id = root.id;
        let final_title = root.text.clone();
        self.windows.push(ScriptUiWindowDescriptor {
            id: win_id,
            window_type,
            title: final_title,
            shown: false,
            closed: false,
            centered: false,
            resizeable,
            root,
        });
        Ok((win_id, root_id))
    }

    /// Adds a child control or resource-string subtree to `parent_id` inside `win_id`.
    pub fn add_child(
        &mut self,
        win_id: u64,
        parent_id: u64,
        kind_or_res: &str,
        bounds: Option<ScriptUiBounds>,
        text: Option<&str>,
        items: Option<Vec<String>>,
    ) -> Result<u64, String> {
        let trimmed = kind_or_res.trim();
        let mut child = if trimmed.contains('{') {
            let parsed = parse_resource_string(trimmed)?;
            self.materialize_resource(&parsed)
        } else {
            let kind = ScriptUiKind::from_type_str(trimmed);
            let id = self.alloc_id();
            ScriptUiNode::new(id, kind, text.unwrap_or(""))
        };
        if let Some(b) = bounds {
            child.bounds = Some(b);
        }
        if let Some(t) = text
            && !t.is_empty()
        {
            child.text = t.to_string();
        }
        if let Some(list) = items {
            child.items = list;
            if !child.items.is_empty() && child.selection.is_none() {
                child.selection = Some(0);
            }
        }
        let child_id = child.id;
        let parent = self
            .node_mut(win_id, parent_id)
            .ok_or_else(|| format!("ScriptUI parent node ({win_id}, {parent_id}) not found"))?;
        parent.children.push(child);
        Ok(child_id)
    }

    pub fn window(&self, win_id: u64) -> Option<&ScriptUiWindowDescriptor> {
        self.windows.iter().find(|w| w.id == win_id)
    }

    pub fn window_mut(&mut self, win_id: u64) -> Option<&mut ScriptUiWindowDescriptor> {
        self.windows.iter_mut().find(|w| w.id == win_id)
    }

    pub fn node(&self, win_id: u64, node_id: u64) -> Option<&ScriptUiNode> {
        self.window(win_id)?.root.find_by_id(node_id)
    }

    pub fn node_mut(&mut self, win_id: u64, node_id: u64) -> Option<&mut ScriptUiNode> {
        self.window_mut(win_id)?.root.find_by_id_mut(node_id)
    }

    pub fn set_callback_flag(&mut self, win_id: u64, node_id: u64, event: &str) {
        if let Some(n) = self.node_mut(win_id, node_id) {
            match event {
                "onClick" => n.has_on_click = true,
                "onChange" => n.has_on_change = true,
                "onChanging" => n.has_on_changing = true,
                "onResize" | "onResizing" => n.has_on_resize = true,
                "onDraw" => n.has_on_draw = true,
                _ => {}
            }
        }
    }

    pub fn descriptors(&self) -> Vec<ScriptUiWindowDescriptor> {
        self.windows.clone()
    }

    fn materialize_resource(&mut self, res: &ResNode) -> ScriptUiNode {
        let id = self.alloc_id();
        let mut node = ScriptUiNode::new(id, res.kind, "");
        node.name = res.name.clone();
        for (k, v) in &res.props {
            apply_resource_prop(&mut node, k, v);
        }
        for child in &res.children {
            let child_node = self.materialize_resource(child);
            node.children.push(child_node);
        }
        node
    }
}

fn apply_resource_prop(node: &mut ScriptUiNode, key: &str, val: &ResValue) {
    match key.to_ascii_lowercase().as_str() {
        "text" | "title" => {
            if let ResValue::Str(s) = val {
                node.text = s.clone();
            }
        }
        "name" => {
            if let ResValue::Str(s) = val {
                node.name = Some(s.clone());
            }
        }
        "value" => match val {
            ResValue::Num(n) => node.value = *n,
            ResValue::Bool(b) => {
                node.checked = *b;
                node.value = if *b { 1.0 } else { 0.0 };
            }
            _ => {}
        },
        "minvalue" => {
            if let ResValue::Num(n) = val {
                node.min_value = *n;
            }
        }
        "maxvalue" => {
            if let ResValue::Num(n) = val {
                node.max_value = *n;
            }
        }
        "orientation" => {
            if let ResValue::Str(s) = val {
                node.orientation = ScriptUiOrientation::from_str_loose(s);
            }
        }
        "spacing" => {
            if let ResValue::Num(n) = val {
                node.spacing = *n;
            }
        }
        "margins" => match val {
            ResValue::Num(n) => node.margins = [*n; 4],
            ResValue::Array(arr) => {
                let nums: Vec<f64> = arr.iter().filter_map(|v| if let ResValue::Num(n) = v { Some(*n) } else { None }).collect();
                if nums.len() == 4 {
                    node.margins = [nums[0], nums[1], nums[2], nums[3]];
                } else if nums.len() == 2 {
                    node.margins = [nums[0], nums[1], nums[0], nums[1]];
                } else if nums.len() == 1 {
                    node.margins = [nums[0]; 4];
                }
            }
            _ => {}
        },
        "alignchildren" => match val {
            ResValue::Str(s) => node.align_children = [s.clone(), s.clone()],
            ResValue::Array(arr) => {
                if let Some(ResValue::Str(a)) = arr.first() {
                    node.align_children[0] = a.clone();
                }
                if let Some(ResValue::Str(b)) = arr.get(1) {
                    node.align_children[1] = b.clone();
                }
            }
            _ => {}
        },
        "preferredsize" | "size" => {
            if let ResValue::Array(arr) = val
                && arr.len() >= 2
                && let (ResValue::Num(w), ResValue::Num(h)) = (&arr[0], &arr[1])
            {
                node.preferred_size = Some([*w, *h]);
            }
        }
        "bounds" => {
            if let ResValue::Array(arr) = val {
                let nums: Vec<f64> = arr.iter().filter_map(|v| if let ResValue::Num(n) = v { Some(*n) } else { None }).collect();
                node.bounds = ScriptUiBounds::from_slice(&nums);
            }
        }
        "enabled" => {
            if let ResValue::Bool(b) = val {
                node.enabled = *b;
            }
        }
        "visible" => {
            if let ResValue::Bool(b) = val {
                node.visible = *b;
            }
        }
        "helptip" => {
            if let ResValue::Str(s) = val {
                node.help_tip = s.clone();
            }
        }
        "items" => {
            if let ResValue::Array(arr) = val {
                node.items = arr
                    .iter()
                    .map(|v| match v {
                        ResValue::Str(s) => s.clone(),
                        ResValue::Num(n) => format!("{n}"),
                        ResValue::Bool(b) => b.to_string(),
                        _ => String::new(),
                    })
                    .collect();
            }
        }
        "selection" => {
            if let ResValue::Num(n) = val
                && *n >= 0.0
            {
                node.selection = Some(*n as usize);
            }
        }
        "properties" => {
            if let ResValue::Map(entries) = val {
                for (pk, pv) in entries {
                    apply_resource_prop(node, pk, pv);
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Adobe ScriptUI Resource String Parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ResNode {
    name: Option<String>,
    kind: ScriptUiKind,
    props: Vec<(String, ResValue)>,
    children: Vec<ResNode>,
}

#[derive(Clone, Debug)]
enum ResValue {
    Str(String),
    Num(f64),
    Bool(bool),
    Array(Vec<ResValue>),
    Map(Vec<(String, ResValue)>),
}

fn parse_resource_string(src: &str) -> Result<ResNode, String> {
    let mut p = ResParser { src, bytes: src.as_bytes(), pos: 0, depth: 0 };
    p.skip_ws();
    let first = p.parse_ident()?;
    p.skip_ws();
    let (name, kind_str) = if p.eat(b':') {
        p.skip_ws();
        (Some(first), p.parse_ident()?)
    } else {
        (None, first)
    };
    p.skip_ws();
    p.parse_block(name, ScriptUiKind::from_type_str(&kind_str))
}

struct ResParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> ResParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, b: u8) -> bool {
        if self.peek() == Some(b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn skip_ws(&mut self) {
        loop {
            while let Some(b) = self.peek() {
                if b.is_ascii_whitespace() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.peek() == Some(b'/') && self.bytes.get(self.pos + 1) == Some(&b'/') {
                self.pos += 2;
                while let Some(b) = self.peek() {
                    self.pos += 1;
                    if b == b'\n' {
                        break;
                    }
                }
                continue;
            }
            if self.peek() == Some(b'/') && self.bytes.get(self.pos + 1) == Some(&b'*') {
                self.pos += 2;
                while self.pos + 1 < self.bytes.len() {
                    if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                        self.pos += 2;
                        break;
                    }
                    self.pos += 1;
                }
                continue;
            }
            break;
        }
    }

    fn parse_ident(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("ScriptUI resource: expected identifier at offset {}", self.pos));
        }
        Ok(self.src[start..self.pos].to_string())
    }

    fn parse_string(&mut self) -> Result<String, String> {
        let Some(quote) = self.peek() else {
            return Err("ScriptUI resource: unexpected EOF in string".to_string());
        };
        if quote != b'\'' && quote != b'"' {
            return Err("ScriptUI resource: expected quote".to_string());
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            self.pos += ch.len_utf8();
            if ch as u32 == quote as u32 {
                return Ok(out);
            }
            if ch == '\\' && self.pos < self.bytes.len() {
                let esc = self.src[self.pos..].chars().next().unwrap();
                self.pos += esc.len_utf8();
                match esc {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    other => out.push(other),
                }
            } else {
                out.push(ch);
            }
        }
        Err("ScriptUI resource: unterminated string".to_string())
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'-' | b'+')) {
            self.pos += 1;
        }
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'.' || b == b'e' || b == b'E' {
                self.pos += 1;
            } else {
                break;
            }
        }
        self.src[start..self.pos].parse::<f64>().map_err(|_| format!("ScriptUI resource: invalid number '{}'", &self.src[start..self.pos]))
    }

    fn parse_block(&mut self, name: Option<String>, kind: ScriptUiKind) -> Result<ResNode, String> {
        self.depth += 1;
        if self.depth > 64 {
            return Err("ScriptUI resource: maximum nesting depth exceeded".to_string());
        }
        if !self.eat(b'{') {
            return Err(format!("ScriptUI resource: expected '{{' at offset {}", self.pos));
        }
        let mut props = Vec::new();
        let mut children = Vec::new();
        loop {
            self.skip_ws();
            if self.eat(b'}') {
                break;
            }
            if self.peek().is_none() {
                return Err("ScriptUI resource: unclosed '{'".to_string());
            }
            let key = if matches!(self.peek(), Some(b'\'' | b'"')) { self.parse_string()? } else { self.parse_ident()? };
            self.skip_ws();
            if self.eat(b':') {
                self.skip_ws();
                // Look ahead: is this a nested child widget (`childName: Button { ... }`) or a property value?
                if self.peek().is_some_and(|b| b.is_ascii_alphabetic()) {
                    let saved = self.pos;
                    let ident = self.parse_ident()?;
                    self.skip_ws();
                    if self.peek() == Some(b'{') {
                        let child = self.parse_block(Some(key), ScriptUiKind::from_type_str(&ident))?;
                        children.push(child);
                    } else if ident == "true" {
                        props.push((key, ResValue::Bool(true)));
                    } else if ident == "false" {
                        props.push((key, ResValue::Bool(false)));
                    } else {
                        self.pos = saved;
                        let val = self.parse_value()?;
                        props.push((key, val));
                    }
                } else {
                    let val = self.parse_value()?;
                    props.push((key, val));
                }
            } else if self.peek() == Some(b'{') {
                // Anonymous child widget: `Button { text: 'OK' }`
                let child = self.parse_block(None, ScriptUiKind::from_type_str(&key))?;
                children.push(child);
            } else {
                return Err(format!("ScriptUI resource: expected ':' or '{{' after '{key}'"));
            }
            self.skip_ws();
            let _ = self.eat(b',');
        }
        self.depth -= 1;
        Ok(ResNode { name, kind, props, children })
    }

    fn parse_value(&mut self) -> Result<ResValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'\'' | b'"') => Ok(ResValue::Str(self.parse_string()?)),
            Some(b'0'..=b'9' | b'-' | b'+') => Ok(ResValue::Num(self.parse_number()?)),
            Some(b'[') => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    if self.eat(b']') {
                        break;
                    }
                    items.push(self.parse_value()?);
                    self.skip_ws();
                    if !self.eat(b',') {
                        self.skip_ws();
                        if !self.eat(b']') {
                            return Err("ScriptUI resource: expected ']'".to_string());
                        }
                        break;
                    }
                }
                Ok(ResValue::Array(items))
            }
            Some(b'{') => {
                self.pos += 1;
                let mut entries = Vec::new();
                loop {
                    self.skip_ws();
                    if self.eat(b'}') {
                        break;
                    }
                    let k = if matches!(self.peek(), Some(b'\'' | b'"')) { self.parse_string()? } else { self.parse_ident()? };
                    self.skip_ws();
                    if !self.eat(b':') {
                        return Err(format!("ScriptUI resource: expected ':' in map for '{k}'"));
                    }
                    let v = self.parse_value()?;
                    entries.push((k, v));
                    self.skip_ws();
                    let _ = self.eat(b',');
                }
                Ok(ResValue::Map(entries))
            }
            Some(_) => {
                let id = self.parse_ident()?;
                match id.as_str() {
                    "true" => Ok(ResValue::Bool(true)),
                    "false" => Ok(ResValue::Bool(false)),
                    _ => Ok(ResValue::Str(id)),
                }
            }
            None => Err("ScriptUI resource: unexpected EOF in value".to_string()),
        }
    }
}
