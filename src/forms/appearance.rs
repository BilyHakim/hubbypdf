use std::{collections::BTreeMap, ops::Range};

use lopdf::{
    Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream,
    content::{Content, Operation},
};
use pdfium_render::prelude::*;

// Keep the authored frame and clipping path around PDFium's newly formatted text.
pub(super) fn restore(
    source: &[u8],
    saved: &[u8],
    open_pages: &BTreeMap<i32, FPDF_PAGE>,
    bindings: &dyn PdfiumLibraryBindings,
) -> lopdf::Result<Option<Vec<u8>>> {
    let original = Document::load_mem(source)?;
    let edited = Document::load_mem(saved)?;
    let mut updates = BTreeMap::new();
    for (page_index, (old_page, new_page)) in
        original.page_iter().zip(edited.page_iter()).enumerate()
    {
        let old_widgets = original.get_page_annotations(old_page)?;
        let new_widgets = edited.get_page_annotations(new_page)?;
        if old_widgets.len() != new_widgets.len() {
            continue;
        }
        for (index, (old, new)) in old_widgets.into_iter().zip(new_widgets).enumerate() {
            if let Some((id, operations)) = restore_widget(&original, &edited, old, new, || {
                let page = *open_pages.get(&(page_index as i32))?;
                text_bounds(bindings, page, index as i32)
            }) {
                let mut stream = edited.get_object(id)?.as_stream()?.clone();
                stream.set_plain_content(Content { operations }.encode()?);
                updates.insert(id, stream);
            }
        }
    }
    if updates.is_empty() {
        return Ok(None);
    }
    let mut update = IncrementalDocument::create_from(saved.to_vec(), edited);
    for (id, stream) in updates {
        update.new_document.set_object(id, stream);
    }
    let mut bytes = Vec::new();
    update.save_to(&mut bytes)?;
    Ok(Some(bytes))
}

fn normal<'a>(doc: &'a Document, widget: &Dictionary) -> Option<(ObjectId, &'a Stream)> {
    let ap = doc.get_dict_in_dict(widget, b"AP").ok()?;
    let id = ap.get(b"N").ok()?.as_reference().ok()?;
    Some((id, doc.get_object(id).ok()?.as_stream().ok()?))
}

fn restore_widget(
    original: &Document,
    edited: &Document,
    old: &Dictionary,
    new: &Dictionary,
    bounds: impl FnOnce() -> Option<(f32, f32)>,
) -> Option<(ObjectId, Vec<Operation>)> {
    if new.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Widget")
        || old.get(b"T").ok() != new.get(b"T").ok()
    {
        return None;
    }
    let field_type = new.get(b"FT").and_then(Object::as_name).ok()?;
    let is_combo = field_type == b"Ch" && new.get(b"Ff").ok()?.as_i64().ok()? & (1 << 17) != 0;
    if field_type != b"Tx" && !is_combo {
        return None;
    }
    let (_, old_stream) = normal(original, old)?;
    let (id, new_stream) = normal(edited, new)?;
    if original.has_object(id) || !same_style(original, edited, old, new) {
        return None;
    }
    let old_bytes = old_stream.get_plain_content_with_limit(64 * 1024).ok()?;
    let new_bytes = new_stream.get_plain_content_with_limit(64 * 1024).ok()?;
    if old_bytes == new_bytes {
        return None;
    }
    let bbox = box_coordinates(new_stream)?;
    if box_coordinates(old_stream)?
        .iter()
        .zip(bbox)
        .any(|(old, new)| (old - new).abs() > 0.01)
    {
        return None;
    }
    let mut previous = Content::decode(&old_bytes).ok()?.operations;
    let generated = Content::decode(&new_bytes).ok()?.operations;
    let replace = text_section(&previous).or_else(|| {
        // A cleared field can still have an authored /Tx clip and frame.
        let end = previous.iter().position(|op| op.operator == "EMC")?;
        let start = previous.iter().position(|op| op.operator == "BMC")?;
        let in_text = previous[start].operands.as_slice() == [Object::Name(b"Tx".to_vec())];
        (in_text && end > start + 1 && previous[end - 1].operator == "Q")
            .then_some(end - 1..end - 1)
    })?;
    // These operators can draw the old frame without relying on the old resource dictionary.
    if previous[..replace.start]
        .iter()
        .chain(&previous[replace.end..])
        .any(|op| {
            !matches!(
                op.operator.as_str(),
                "q" | "Q"
                    | "re"
                    | "m"
                    | "l"
                    | "h"
                    | "W"
                    | "W*"
                    | "n"
                    | "f"
                    | "f*"
                    | "S"
                    | "s"
                    | "g"
                    | "G"
                    | "rg"
                    | "RG"
                    | "k"
                    | "K"
                    | "w"
                    | "J"
                    | "j"
                    | "d"
                    | "BMC"
                    | "EMC"
            )
        })
    {
        return None;
    }
    let mut text = match text_section(&generated) {
        Some(range) => generated[range].to_vec(),
        None if !generated.iter().any(|op| op.operator == "BT") => Vec::new(),
        None => return None,
    };
    if is_combo && !text.is_empty() {
        let alignment = new.get(b"Q").and_then(Object::as_i64).unwrap_or(0);
        if matches!(alignment, 1 | 2) {
            let (left, right) = bounds()?;
            let offset = if alignment == 1 {
                (bbox[0] + bbox[2] - left - right) / 2.0
            } else {
                bbox[2] - right - 2.0
            };
            if offset.is_finite() && left + offset >= bbox[0] {
                let position = text
                    .iter_mut()
                    .find(|op| matches!(op.operator.as_str(), "Td" | "Tm"))?;
                let x = if position.operator == "Td" { 0 } else { 4 };
                let x = position.operands.get_mut(x)?;
                *x = (x.as_float().ok()? + offset).into();
            }
        }
    }
    previous.splice(replace, text);
    Some((id, previous))
}

fn same_style(original: &Document, edited: &Document, old: &Dictionary, new: &Dictionary) -> bool {
    for (group, keys) in [
        (b"MK", &[b"BG".as_slice(), b"BC"][..]),
        (b"BS", &[b"S".as_slice(), b"W", b"D"][..]),
    ] {
        let old = original.get_dict_in_dict(old, group).ok();
        let new = edited.get_dict_in_dict(new, group).ok();
        if keys.iter().any(|key| {
            let (a, b) = (
                old.and_then(|d| d.get(key).ok()),
                new.and_then(|d| d.get(key).ok()),
            );
            a != b && !a.zip(b).is_some_and(|(a, b)| same_numbers(a, b))
        }) {
            return false;
        }
    }
    true
}

fn same_numbers(a: &Object, b: &Object) -> bool {
    match (a, b) {
        (Object::Array(a), Object::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_numbers(a, b))
        }
        _ => a
            .as_float()
            .ok()
            .zip(b.as_float().ok())
            .is_some_and(|(a, b)| (a - b).abs() < 0.0001),
    }
}

fn text_section(ops: &[Operation]) -> Option<Range<usize>> {
    let start = ops.iter().position(|op| op.operator == "BT")?;
    let end = ops.iter().position(|op| op.operator == "ET")?;
    if end <= start
        || ops[start + 1..end].iter().any(|op| op.operator == "BT")
        || ops[end + 1..].iter().any(|op| op.operator == "BT")
    {
        return None;
    }
    Some(start..end + 1)
}

fn box_coordinates(stream: &Stream) -> Option<[f32; 4]> {
    if let Ok(matrix) = stream.dict.get(b"Matrix") {
        let matrix = matrix.as_array().ok()?;
        if matrix.len() != 6
            || !matrix
                .iter()
                .zip([1., 0., 0., 1., 0., 0.])
                .all(|(value, expected)| value.as_float().ok() == Some(expected))
        {
            return None;
        }
    }
    let bbox: &[Object; 4] = stream
        .dict
        .get(b"BBox")
        .ok()?
        .as_array()
        .ok()?
        .as_slice()
        .try_into()
        .ok()?;
    Some([
        bbox[0].as_float().ok()?,
        bbox[1].as_float().ok()?,
        bbox[2].as_float().ok()?,
        bbox[3].as_float().ok()?,
    ])
}

fn text_bounds(
    bindings: &dyn PdfiumLibraryBindings,
    page: FPDF_PAGE,
    index: i32,
) -> Option<(f32, f32)> {
    let widget = bindings.FPDFPage_GetAnnot(page, index);
    if widget.is_null() {
        return None;
    }
    let mut bounds: Option<(f32, f32)> = None;
    for index in 0..bindings.FPDFAnnot_GetObjectCount(widget) {
        let object = bindings.FPDFAnnot_GetObject(widget, index);
        if bindings.FPDFPageObj_GetType(object) != 1 {
            continue;
        }
        let (mut left, mut bottom, mut right, mut top) = (0.0, 0.0, 0.0, 0.0);
        if bindings.is_true(bindings.FPDFPageObj_GetBounds(
            object,
            &mut left,
            &mut bottom,
            &mut right,
            &mut top,
        )) {
            let (min, max) = bounds.unwrap_or((left, right));
            bounds = Some((min.min(left), max.max(right)));
        }
    }
    bindings.FPDFPage_CloseAnnot(widget);
    bounds
}
