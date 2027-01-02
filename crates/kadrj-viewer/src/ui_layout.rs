//! Headless UI layout state: action placement matrix (`Right` / `More` / `Floating` / `Hidden`),
//! Quick Access Toolbar (`QAT`), and bottom-bar interface editing (3 blocks, item order, `|` separators).

use kadrj_platform::{ActionPlacement, BottomBarBlockId, UiLayoutConfig};

pub const SEPARATOR_ITEM: &str = "|";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolActionId {
    Properties,
    BatchMode,
    DeleteToTrash,
    RotateLeft,
    RotateRight,
    FlipHorizontal,
    FlipVertical,
    CropAndHorizon,
    Annotate,
    PdfStampSign,
    CompressResize,
    PdfTextOcr,
    PdfSearch,
    PdfPageOrganizer,
    PdfReadingMode,
    ContactSheet,
}

impl ToolActionId {
    pub const ALL: &'static [Self] = &[
        Self::Properties,
        Self::BatchMode,
        Self::DeleteToTrash,
        Self::RotateLeft,
        Self::RotateRight,
        Self::FlipHorizontal,
        Self::FlipVertical,
        Self::CropAndHorizon,
        Self::Annotate,
        Self::PdfStampSign,
        Self::CompressResize,
        Self::PdfTextOcr,
        Self::PdfSearch,
        Self::PdfPageOrganizer,
        Self::PdfReadingMode,
        Self::ContactSheet,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Properties => "props",
            Self::DeleteToTrash => "delete",
            Self::RotateLeft => "rot_left",
            Self::RotateRight => "rot_right",
            Self::FlipHorizontal => "flip_h",
            Self::FlipVertical => "flip_v",
            Self::CropAndHorizon => "crop",
            Self::Annotate => "annotate",
            Self::CompressResize => "compress",
            Self::BatchMode => "batch",
            Self::ContactSheet => "contact_sheet",
            Self::PdfTextOcr => "pdf_text",
            Self::PdfSearch => "pdf_search",
            Self::PdfStampSign => "pdf_stamp",
            Self::PdfPageOrganizer => "pdf_organizer",
            Self::PdfReadingMode => "pdf_reading_mode",
        }
    }

    #[must_use]
    pub fn parse_id(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("resize") {
            return Some(Self::CompressResize);
        }
        Self::ALL
            .iter()
            .copied()
            .find(|item| item.id().eq_ignore_ascii_case(trimmed))
    }

    #[must_use]
    pub const fn default_placement(self) -> ActionPlacement {
        match self {
            Self::Properties | Self::BatchMode | Self::DeleteToTrash => ActionPlacement::Right,
            Self::RotateLeft
            | Self::RotateRight
            | Self::FlipHorizontal
            | Self::FlipVertical
            | Self::CropAndHorizon
            | Self::Annotate
            | Self::PdfStampSign
            | Self::CompressResize
            | Self::PdfTextOcr
            | Self::PdfSearch => ActionPlacement::Floating,
            Self::PdfPageOrganizer | Self::PdfReadingMode => ActionPlacement::More,
            Self::ContactSheet => ActionPlacement::Hidden,
        }
    }

    #[must_use]
    pub const fn is_planned(self) -> bool {
        matches!(
            self,
            Self::BatchMode | Self::ContactSheet | Self::PdfPageOrganizer
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QatActionId {
    Filmstrip,
    Print,
    OpenFile,
    CopyImage,
    Fullscreen,
    Properties,
    Settings,
}

impl QatActionId {
    pub const ALL: &'static [Self] = &[
        Self::Filmstrip,
        Self::Print,
        Self::OpenFile,
        Self::CopyImage,
        Self::Fullscreen,
        Self::Properties,
        Self::Settings,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Filmstrip => "filmstrip",
            Self::Print => "print",
            Self::OpenFile => "open_file",
            Self::CopyImage => "copy_image",
            Self::Fullscreen => "fullscreen",
            Self::Properties => "props",
            Self::Settings => "settings",
        }
    }

    #[must_use]
    pub fn parse_id(raw: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|item| item.id().eq_ignore_ascii_case(raw.trim()))
    }
}

#[must_use]
pub fn configured_action_placement(cfg: &UiLayoutConfig, action: ToolActionId) -> ActionPlacement {
    cfg.action_placements
        .get(action.id())
        .or_else(|| {
            (action == ToolActionId::CompressResize)
                .then(|| cfg.action_placements.get("resize"))
                .flatten()
        })
        .copied()
        .unwrap_or_else(|| action.default_placement())
}

#[must_use]
pub fn effective_action_placement(cfg: &UiLayoutConfig, action: ToolActionId) -> ActionPlacement {
    let raw = configured_action_placement(cfg, action);
    if raw == ActionPlacement::Floating && !cfg.floating_toolbar_enabled {
        ActionPlacement::More
    } else {
        raw
    }
}

#[must_use]
pub fn ordered_tool_actions(cfg: &UiLayoutConfig) -> Vec<ToolActionId> {
    let mut out = Vec::with_capacity(ToolActionId::ALL.len());
    for raw in &cfg.action_order {
        if let Some(action) = ToolActionId::parse_id(raw)
            && !out.contains(&action)
        {
            out.push(action);
        }
    }
    for &action in ToolActionId::ALL {
        if !out.contains(&action) {
            out.push(action);
        }
    }
    out
}

pub fn move_tool_action_order(
    cfg: &mut UiLayoutConfig,
    action: ToolActionId,
    delta: isize,
) -> bool {
    let mut ordered = ordered_tool_actions(cfg);
    let Some(pos) = ordered.iter().position(|&item| item == action) else {
        return false;
    };
    let Ok(next_signed) = isize::try_from(pos).map(|val| val + delta) else {
        return false;
    };
    let Ok(next_pos) = usize::try_from(next_signed) else {
        return false;
    };
    if next_pos >= ordered.len() || next_pos == pos {
        return false;
    }
    ordered.swap(pos, next_pos);
    cfg.action_order = ordered
        .into_iter()
        .map(|item| item.id().to_string())
        .collect();
    true
}

pub fn reorder_tool_action(
    cfg: &mut UiLayoutConfig,
    dragged: ToolActionId,
    target: ToolActionId,
) -> bool {
    if dragged == target {
        return false;
    }
    let mut ordered = ordered_tool_actions(cfg);
    let Some(from_idx) = ordered.iter().position(|&item| item == dragged) else {
        return false;
    };
    let Some(to_idx) = ordered.iter().position(|&item| item == target) else {
        return false;
    };
    let item = ordered.remove(from_idx);
    ordered.insert(to_idx, item);
    cfg.action_order = ordered
        .into_iter()
        .map(|act| act.id().to_string())
        .collect();
    true
}

pub fn reset_action_matrix(cfg: &mut UiLayoutConfig) {
    cfg.action_placements.clear();
    cfg.action_order.clear();
}

#[must_use]
pub fn actions_in_placement(cfg: &UiLayoutConfig, target: ActionPlacement) -> Vec<ToolActionId> {
    ordered_tool_actions(cfg)
        .into_iter()
        .filter(|&action| effective_action_placement(cfg, action) == target)
        .collect()
}

pub fn set_action_placement(
    cfg: &mut UiLayoutConfig,
    action: ToolActionId,
    placement: ActionPlacement,
) {
    if action == ToolActionId::CompressResize {
        cfg.action_placements.remove("resize");
    }
    if placement == action.default_placement() {
        cfg.action_placements.remove(action.id());
    } else {
        cfg.action_placements
            .insert(action.id().to_string(), placement);
    }
}

#[must_use]
pub fn active_qat_actions(cfg: &UiLayoutConfig) -> Vec<QatActionId> {
    cfg.qat_actions
        .iter()
        .filter_map(|raw| QatActionId::parse_id(raw))
        .collect()
}

pub fn toggle_qat_action(cfg: &mut UiLayoutConfig, action: QatActionId) {
    let key = action.id();
    if let Some(pos) = cfg
        .qat_actions
        .iter()
        .position(|existing| existing.eq_ignore_ascii_case(key))
    {
        cfg.qat_actions.remove(pos);
    } else {
        cfg.qat_actions.push(key.to_string());
    }
}

#[must_use]
pub const fn block_key(block: BottomBarBlockId) -> &'static str {
    match block {
        BottomBarBlockId::Zoom => "zoom",
        BottomBarBlockId::Navigation => "navigation",
        BottomBarBlockId::Actions => "actions",
    }
}

#[must_use]
pub fn default_block_items(block: BottomBarBlockId) -> Vec<String> {
    match block {
        BottomBarBlockId::Zoom => vec![
            "zoom_controls".to_string(),
            "backdrop_or_pdf_modes".to_string(),
        ],
        BottomBarBlockId::Navigation => vec![
            "nav_prev".to_string(),
            "nav_fullscreen".to_string(),
            "nav_next".to_string(),
        ],
        BottomBarBlockId::Actions => vec!["right_actions".to_string(), "more_menu".to_string()],
    }
}

#[must_use]
pub fn resolved_block_items(cfg: &UiLayoutConfig, block: BottomBarBlockId) -> Vec<String> {
    let defaults = default_block_items(block);
    let Some(custom) = cfg.bottom_bar_items.get(block_key(block)) else {
        return defaults;
    };
    let mut out = Vec::with_capacity(custom.len());
    for token in custom {
        if token == SEPARATOR_ITEM || defaults.contains(token) {
            out.push(token.clone());
        }
    }
    for required in defaults {
        if !out.contains(&required) {
            out.push(required);
        }
    }
    out
}

pub fn move_bottom_block(cfg: &mut UiLayoutConfig, block: BottomBarBlockId, delta: isize) -> bool {
    let Some(pos) = cfg.bottom_bar_blocks.iter().position(|&b| b == block) else {
        return false;
    };
    let Ok(next_signed) = isize::try_from(pos).map(|val| val + delta) else {
        return false;
    };
    let Ok(next_pos) = usize::try_from(next_signed) else {
        return false;
    };
    if next_pos >= cfg.bottom_bar_blocks.len() || next_pos == pos {
        return false;
    }
    cfg.bottom_bar_blocks.swap(pos, next_pos);
    true
}

pub fn move_block_item(
    cfg: &mut UiLayoutConfig,
    block: BottomBarBlockId,
    index: usize,
    delta: isize,
) -> bool {
    let mut items = resolved_block_items(cfg, block);
    if index >= items.len() {
        return false;
    }
    let Ok(next_signed) = isize::try_from(index).map(|val| val + delta) else {
        return false;
    };
    let Ok(next_index) = usize::try_from(next_signed) else {
        return false;
    };
    if next_index >= items.len() || next_index == index {
        return false;
    }
    items.swap(index, next_index);
    cfg.bottom_bar_items
        .insert(block_key(block).to_string(), items);
    true
}

pub fn insert_block_separator(
    cfg: &mut UiLayoutConfig,
    block: BottomBarBlockId,
    index: usize,
) -> bool {
    let mut items = resolved_block_items(cfg, block);
    let pos = index.min(items.len());
    if pos == 0 || pos >= items.len() {
        return false;
    }
    if items[pos] == SEPARATOR_ITEM || items[pos - 1] == SEPARATOR_ITEM {
        return false;
    }
    items.insert(pos, SEPARATOR_ITEM.to_string());
    cfg.bottom_bar_items
        .insert(block_key(block).to_string(), items);
    true
}

pub fn remove_block_separator(
    cfg: &mut UiLayoutConfig,
    block: BottomBarBlockId,
    index: usize,
) -> bool {
    let mut items = resolved_block_items(cfg, block);
    if index >= items.len() || items[index] != SEPARATOR_ITEM {
        return false;
    }
    items.remove(index);
    cfg.bottom_bar_items
        .insert(block_key(block).to_string(), items);
    true
}

pub fn reset_bottom_bar_layout(cfg: &mut UiLayoutConfig) {
    cfg.bottom_bar_blocks = vec![
        BottomBarBlockId::Zoom,
        BottomBarBlockId::Navigation,
        BottomBarBlockId::Actions,
    ];
    cfg.bottom_bar_items.clear();
}

#[cfg(test)]
mod tests {
    use kadrj_platform::{ActionPlacement, BottomBarBlockId, UiLayoutConfig};

    use super::{
        QatActionId, SEPARATOR_ITEM, ToolActionId, actions_in_placement, active_qat_actions,
        effective_action_placement, insert_block_separator, move_block_item, move_bottom_block,
        move_tool_action_order, ordered_tool_actions, remove_block_separator, reorder_tool_action,
        reset_action_matrix, reset_bottom_bar_layout, resolved_block_items, set_action_placement,
        toggle_qat_action,
    };

    #[test]
    fn future_tools_are_hidden_by_default_and_floating_falls_back_to_more_when_disabled() {
        let mut cfg = UiLayoutConfig::default();
        assert_eq!(
            actions_in_placement(&cfg, ActionPlacement::Right),
            vec![
                ToolActionId::Properties,
                ToolActionId::BatchMode,
                ToolActionId::DeleteToTrash,
            ]
        );
        assert_eq!(
            actions_in_placement(&cfg, ActionPlacement::More),
            vec![ToolActionId::PdfPageOrganizer, ToolActionId::PdfReadingMode]
        );
        assert_eq!(
            actions_in_placement(&cfg, ActionPlacement::Floating),
            vec![
                ToolActionId::RotateLeft,
                ToolActionId::RotateRight,
                ToolActionId::FlipHorizontal,
                ToolActionId::FlipVertical,
                ToolActionId::CropAndHorizon,
                ToolActionId::Annotate,
                ToolActionId::PdfStampSign,
                ToolActionId::CompressResize,
                ToolActionId::PdfTextOcr,
                ToolActionId::PdfSearch,
            ]
        );
        assert_eq!(
            effective_action_placement(&cfg, ToolActionId::ContactSheet),
            ActionPlacement::Hidden
        );
        assert!(ToolActionId::BatchMode.is_planned());
        assert!(!ToolActionId::PdfTextOcr.is_planned());
        assert!(!ToolActionId::PdfSearch.is_planned());
        assert!(!ToolActionId::PdfStampSign.is_planned());
        assert!(ToolActionId::PdfPageOrganizer.is_planned());
        assert!(!ToolActionId::PdfReadingMode.is_planned());
        assert!(!ToolActionId::CompressResize.is_planned());
        assert!(!ToolActionId::Annotate.is_planned());

        cfg.floating_toolbar_enabled = false;
        assert_eq!(
            actions_in_placement(&cfg, ActionPlacement::More),
            vec![
                ToolActionId::RotateLeft,
                ToolActionId::RotateRight,
                ToolActionId::FlipHorizontal,
                ToolActionId::FlipVertical,
                ToolActionId::CropAndHorizon,
                ToolActionId::Annotate,
                ToolActionId::PdfStampSign,
                ToolActionId::CompressResize,
                ToolActionId::PdfTextOcr,
                ToolActionId::PdfSearch,
                ToolActionId::PdfPageOrganizer,
                ToolActionId::PdfReadingMode,
            ]
        );

        cfg.floating_toolbar_enabled = true;
        assert!(move_tool_action_order(
            &mut cfg,
            ToolActionId::DeleteToTrash,
            -1
        ));
        assert_eq!(
            actions_in_placement(&cfg, ActionPlacement::Right),
            vec![
                ToolActionId::Properties,
                ToolActionId::DeleteToTrash,
                ToolActionId::BatchMode,
            ]
        );

        assert!(reorder_tool_action(
            &mut cfg,
            ToolActionId::FlipHorizontal,
            ToolActionId::RotateLeft
        ));
        assert_eq!(
            actions_in_placement(&cfg, ActionPlacement::Floating)[0],
            ToolActionId::FlipHorizontal
        );

        set_action_placement(&mut cfg, ToolActionId::BatchMode, ActionPlacement::More);
        assert_eq!(
            effective_action_placement(&cfg, ToolActionId::BatchMode),
            ActionPlacement::More
        );

        reset_action_matrix(&mut cfg);
        assert_eq!(ordered_tool_actions(&cfg), ToolActionId::ALL);
        assert_eq!(
            effective_action_placement(&cfg, ToolActionId::BatchMode),
            ActionPlacement::Right
        );
        assert_eq!(
            effective_action_placement(&cfg, ToolActionId::ContactSheet),
            ActionPlacement::Hidden
        );
        assert_eq!(
            effective_action_placement(&cfg, ToolActionId::CompressResize),
            ActionPlacement::Floating
        );
    }

    #[test]
    fn legacy_resize_key_maps_to_unified_compress_resize_without_duplicates() {
        let mut cfg = UiLayoutConfig::default();
        cfg.action_placements
            .insert("resize".to_string(), ActionPlacement::Right);
        cfg.action_order = vec!["resize".to_string(), "compress".to_string()];

        assert_eq!(
            effective_action_placement(&cfg, ToolActionId::CompressResize),
            ActionPlacement::Right
        );
        let ordered = ordered_tool_actions(&cfg);
        assert_eq!(ordered[0], ToolActionId::CompressResize);
        assert_eq!(ordered.len(), ToolActionId::ALL.len());
        set_action_placement(
            &mut cfg,
            ToolActionId::CompressResize,
            ActionPlacement::Floating,
        );
        assert!(!cfg.action_placements.contains_key("resize"));
    }

    #[test]
    fn qat_and_bottom_bar_editing_reorder_blocks_items_and_separators() {
        let mut cfg = UiLayoutConfig::default();
        assert_eq!(
            active_qat_actions(&cfg),
            vec![QatActionId::Filmstrip, QatActionId::Print]
        );
        toggle_qat_action(&mut cfg, QatActionId::CopyImage);
        assert!(active_qat_actions(&cfg).contains(&QatActionId::CopyImage));
        toggle_qat_action(&mut cfg, QatActionId::Print);
        assert!(!active_qat_actions(&cfg).contains(&QatActionId::Print));

        assert!(move_bottom_block(&mut cfg, BottomBarBlockId::Actions, -1));
        assert_eq!(
            cfg.bottom_bar_blocks,
            vec![
                BottomBarBlockId::Zoom,
                BottomBarBlockId::Actions,
                BottomBarBlockId::Navigation,
            ]
        );

        assert!(insert_block_separator(&mut cfg, BottomBarBlockId::Zoom, 1));
        assert_eq!(
            resolved_block_items(&cfg, BottomBarBlockId::Zoom),
            vec!["zoom_controls", SEPARATOR_ITEM, "backdrop_or_pdf_modes"]
        );
        assert!(move_block_item(&mut cfg, BottomBarBlockId::Zoom, 0, 1));
        assert!(remove_block_separator(&mut cfg, BottomBarBlockId::Zoom, 0));

        reset_bottom_bar_layout(&mut cfg);
        assert_eq!(
            cfg.bottom_bar_blocks,
            vec![
                BottomBarBlockId::Zoom,
                BottomBarBlockId::Navigation,
                BottomBarBlockId::Actions,
            ]
        );
    }
}
