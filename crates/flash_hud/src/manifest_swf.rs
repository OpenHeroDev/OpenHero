//! Minimal uncompressed SWF v11 manifest generator (`openhero_widget_manifest.swf`).
//!
//! Loading this manifest into `_root.openheroMenuHost` via `MovieClipLoader`
//! triggers Ruffle's synchronous `ImportAssets2` (tag 71) preload for every
//! shared `bwaui_*` widget library used by [`crate::custom_menu::MenuSpec`].

/// Filename registered on [`crate::game::GameData`] for the widget manifest.
pub const WIDGET_MANIFEST_NAME: &str = "openhero_widget_manifest.swf";

/// Core `bwaui_*` libraries and representative exported symbols preloaded by
/// [`build_widget_manifest_swf`].
pub const MANIFEST_IMPORTS: &[(&str, &[&str])] = &[
    (
        "bwaui_lib_containers.swf",
        &[
            "window",
            "window_small",
            "hr",
            "hrx2",
            "hrDashed",
            "hrFade",
            "hrFadeBoth",
            "hrBracket",
            "gridDivider",
        ],
    ),
    (
        "bwaui_standard_window.swf",
        &[
            "StandardWindowFrame",
            "StandardContentFrame",
            "common_dialog_window",
        ],
    ),
    ("bwaui_dialog.swf",
        &[
            "DefaultDialog",
            "ErrorDialog",
            "InputDialog",
            "DualInputDialog",
            "TextAreaDialog",
            "CheckboxDialog",
            "ListDialog",
            "ButtonListDialog",
        ],
    ),
    (
        "bwaui_lib_buttons.swf",
        &[
            "btn_notched",
            "btn_notched_big",
            "btn_notched_big_gold_DL",
            "btn_small",
            "xButtonClose",
            "checkbox",
            "checkbox_label",
        ],
    ),
    (
        "bwaui_buttons.swf",
        &[
            "ButtonWithText",
            "ButtonWithTextAccept",
            "ButtonWithTextDecline",
            "ButtonWithTextDelete",
            "ButtonWithTextGreen",
            "ButtonWithTextRed",
            "smallButtonClose",
        ],
    ),
    ("RadioButton.swf", &["RadioButton"]),
    ("bwaui_slider.swf", &["Slider"]),
    (
        "bwaui_lib_lists.swf",
        &[
            "dropDownMenu",
            "dropDownMenuWithLabel",
            "dropDownList",
            "dropDownItemRenderer",
            "ScrollingList",
            "scrollBarMed",
            "longListItem",
            "OldListItemRenderer",
        ],
    ),
    ("bwaui_pulldown.swf", &["Pulldown"]),
    ("bwaui_lib_textboxes.swf", &["TextInput"]),
    ("bwaui_library_components.swf", &["search"]),
    ("bwaui_lib_icons.swf", &["divider"]),
    ("bwaui_tabs.swf", &["Tabs", "TopTabs"]),
    ("ButtonBar.swf", &["ButtonBar"]),
    ("bwaui_gridview.swf", &["GridView"]),
    (
        "bwaui_bars.swf",
        &[
            "hueable",
            "health",
            "cast",
            "xp",
            "greenLabeled",
            "blueLabeled",
        ],
    ),
    ("bwaui_lib_bars.swf", &["solidGreenFull", "goldbar"]),
    ("bwaui_slot.swf", &["ConversionSlot", "IconSlot"]),
    ("bwaui_modalblocker_window.swf", &["disabled"]),
];

/// Generate an uncompressed SWF v11 (`FWS`) containing `FileAttributes`,
/// `SetBackgroundColor`, `ImportAssets2` (tag 71) entries for every library in
/// [`MANIFEST_IMPORTS`], `ShowFrame`, and `End`.
pub fn build_widget_manifest_swf() -> Vec<u8> {
    let mut body = Vec::with_capacity(2048);

    // FrameSize RECT: 550x400 px -> (0, 11000, 0, 8000) twips.
    // 15 bits per signed field: 5 + 4*15 = 65 bits -> 9 bytes.
    write_rect_550x400(&mut body);
    // FrameRate (8.8 fixed point): 30.0 fps.
    body.extend_from_slice(&30u16.to_be_bytes());
    // FrameCount: 1.
    body.extend_from_slice(&1u16.to_le_bytes());

    // Tag 69: FileAttributes (4 zero bytes = local-only AVM1 SWF).
    write_tag(&mut body, 69, &[0, 0, 0, 0]);
    // Tag 9: SetBackgroundColor (RGB 0, 0, 0).
    write_tag(&mut body, 9, &[0, 0, 0]);

    // Tag 71: ImportAssets2 for each cataloged library.
    let mut next_char_id: u16 = 1;
    let mut payload = Vec::with_capacity(256);
    for &(url, symbols) in MANIFEST_IMPORTS {
        payload.clear();
        payload.extend_from_slice(url.as_bytes());
        payload.push(0); // null terminator
        payload.push(1); // Reserved (must be 1 in SWF8+)
        payload.push(0); // Reserved2 (must be 0 in SWF8+)
        payload.extend_from_slice(&(symbols.len() as u16).to_le_bytes());
        for &sym in symbols {
            payload.extend_from_slice(&next_char_id.to_le_bytes());
            next_char_id = next_char_id.saturating_add(1);
            payload.extend_from_slice(sym.as_bytes());
            payload.push(0);
        }
        write_tag(&mut body, 71, &payload);
    }

    // Tag 1: ShowFrame.
    write_tag(&mut body, 1, &[]);
    // Tag 0: End.
    write_tag(&mut body, 0, &[]);

    let total_len = (8 + body.len()) as u32;
    let mut swf = Vec::with_capacity(total_len as usize);
    swf.extend_from_slice(b"FWS");
    swf.push(11);
    swf.extend_from_slice(&total_len.to_le_bytes());
    swf.extend_from_slice(&body);
    swf
}

fn write_rect_550x400(out: &mut Vec<u8>) {
    // nbits = 15 (0b01111), xmin = 0, xmax = 11000, ymin = 0, ymax = 8000.
    let fields: [(u32, u8); 5] = [
        (15, 5),
        (0, 15),
        (11000, 15),
        (0, 15),
        (8000, 15),
    ];
    let mut bit_buf: u64 = 0;
    let mut bit_count: u8 = 0;
    for (val, width) in fields {
        bit_buf = (bit_buf << width) | u64::from(val);
        bit_count += width;
        while bit_count >= 8 {
            bit_count -= 8;
            out.push((bit_buf >> bit_count) as u8);
            bit_buf &= (1u64 << bit_count) - 1;
        }
    }
    if bit_count > 0 {
        out.push((bit_buf << (8 - bit_count)) as u8);
    }
}

fn write_tag(out: &mut Vec<u8>, code: u16, data: &[u8]) {
    if data.len() < 63 {
        let header = (code << 6) | (data.len() as u16);
        out.extend_from_slice(&header.to_le_bytes());
    } else {
        let header = (code << 6) | 0x3F;
        out.extend_from_slice(&header.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    }
    out.extend_from_slice(data);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_core::swf::{self, Compression, Tag};

    #[test]
    fn manifest_swf_has_valid_v11_header_and_parses_with_ruffle() {
        let bytes = build_widget_manifest_swf();
        assert_eq!(&bytes[0..3], b"FWS");
        assert_eq!(bytes[3], 11);
        let declared_len = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        assert_eq!(declared_len as usize, bytes.len());

        let swf_buf = swf::decompress_swf(&bytes[..]).expect("decompress manifest SWF");
        let parsed = swf::parse_swf(&swf_buf).expect("manifest SWF must parse cleanly");
        assert_eq!(parsed.header.compression(), Compression::None);
        assert_eq!(parsed.header.version(), 11);
        assert_eq!(parsed.header.num_frames(), 1);

        let import_tags: Vec<_> = parsed
            .tags
            .iter()
            .filter_map(|tag| match tag {
                Tag::ImportAssets2 { url, imports } => {
                    Some((url.to_str_lossy(swf::UTF_8), imports.len()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(import_tags.len(), MANIFEST_IMPORTS.len());
        for ((expected_url, expected_syms), (actual_url, actual_count)) in
            MANIFEST_IMPORTS.iter().zip(import_tags.iter())
        {
            assert_eq!(actual_url.as_ref(), *expected_url);
            assert_eq!(*actual_count, expected_syms.len());
        }
    }
}
