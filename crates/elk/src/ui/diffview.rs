//! The diff display: parsing a unified patch into rows with line numbers,
//! folding whitespace-only changes away, and painting the rows the way winc
//! paints its diff view — soft layered shades (whole line, changed words,
//! hairlines, gutter marks), a connector band between the two sides of a
//! split, and an insertion line where one side has no rows.
//!
//! Everything is drawn in one canvas per view so the shading layers stay
//! continuous across the gutter and the band (winc: "一段改动左右连续，不被
//! 竖线切开"); text goes through the same font system the widgets use.

use std::ops::Range;

use cpui::{
    Color, FillRule, Font, FontSystem, Painter, Path, Rect, Sizing, StrokeStyle, TextDirection, Ui,
};

use super::metrics;
use crate::theme::{self, DiffShade};

/// One line of the parsed diff.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Hunk,
    Context,
    Added,
    Removed,
}

/// A parsed diff row with the line numbers its gutter shows.
#[derive(Clone)]
pub(super) struct Row {
    pub(super) kind: Kind,
    pub(super) old: Option<u32>,
    pub(super) new: Option<u32>,
    pub(super) text: String,
}

/// Parses a unified patch into display rows with line numbers. The file
/// headers before the first hunk are skipped; only inside a hunk do +, - and
/// space prefixes mark changes. `ignore_whitespace` folds removed / added
/// pairs that only differ in whitespace into context.
pub(super) fn parse(patch: &str, ignore_whitespace: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let (mut old_no, mut new_no) = (0_u32, 0_u32);
    let mut in_hunk = false;
    for line in patch.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
            let (old_start, new_start) = hunk_start(line);
            old_no = old_start;
            new_no = new_start;
            rows.push(Row {
                kind: Kind::Hunk,
                old: None,
                new: None,
                text: line.to_owned(),
            });
        } else if in_hunk && let Some(text) = line.strip_prefix('+') {
            rows.push(Row {
                kind: Kind::Added,
                old: None,
                new: Some(new_no),
                text: text.replace('\t', "    "),
            });
            new_no += 1;
        } else if in_hunk && let Some(text) = line.strip_prefix('-') {
            rows.push(Row {
                kind: Kind::Removed,
                old: Some(old_no),
                new: None,
                text: text.replace('\t', "    "),
            });
            old_no += 1;
        } else if in_hunk && let Some(text) = line.strip_prefix(' ') {
            rows.push(Row {
                kind: Kind::Context,
                old: Some(old_no),
                new: Some(new_no),
                text: text.replace('\t', "    "),
            });
            old_no += 1;
            new_no += 1;
        }
    }
    if ignore_whitespace {
        return collapse_whitespace(rows);
    }
    rows
}

/// The starting line numbers of a `@@ -a,b +c,d @@` header.
fn hunk_start(header: &str) -> (u32, u32) {
    let number = |part: Option<&str>, sign| {
        part.and_then(|part| part.strip_prefix(sign))
            .and_then(|range| range.split(',').next())
            .and_then(|start| start.parse().ok())
            .unwrap_or(0)
    };
    let mut parts = header.split_whitespace().skip(1);
    (number(parts.next(), '-'), number(parts.next(), '+'))
}

/// Folds removed / added pairs that only differ in whitespace into context.
fn collapse_whitespace(rows: Vec<Row>) -> Vec<Row> {
    let normalize = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = Vec::with_capacity(rows.len());
    for block in blocks(&rows) {
        match block {
            Block::Hunk(row) | Block::Context(row) => out.push(row.clone()),
            Block::Change { old, new } => {
                let mut start = 0;
                for (index, (left, right)) in old.iter().zip(new).enumerate() {
                    if normalize(&left.text) == normalize(&right.text) {
                        out.extend_from_slice(&old[start..index]);
                        out.extend_from_slice(&new[start..index]);
                        out.push(Row {
                            kind: Kind::Context,
                            old: left.old,
                            new: right.new,
                            text: left.text.clone(),
                        });
                        start = index + 1;
                    }
                }
                out.extend_from_slice(&old[start..]);
                out.extend_from_slice(&new[start..]);
            }
        }
    }
    out
}

// ---- word marks ----

/// A changed span inside one line, as a byte range.
type Span = Option<(usize, usize)>;

/// The changed characters of one aligned pair: everything between the common
/// prefix and the common suffix of the two lines, as byte ranges. `None` when
/// the whole line changed (the line fill already covers it) or the lines are
/// equal.
fn word_span(old: &str, new: &str) -> (Span, Span) {
    let matching_bytes = |a: char, b: char| (a == b).then_some(a.len_utf8());
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .map_while(|(a, b)| matching_bytes(a, b))
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .map_while(|(a, b)| matching_bytes(a, b))
        .sum();
    let span =
        |len| (prefix + suffix > 0 && prefix + suffix < len).then_some((prefix, len - suffix));
    (span(old.len()), span(new.len()))
}

/// A shared layout unit: context stays aligned, but changed runs occupy only
/// their own height on either side of the connector.
enum Block<'a> {
    Hunk(&'a Row),
    Context(&'a Row),
    Change { old: &'a [Row], new: &'a [Row] },
}

fn blocks(mut rows: &[Row]) -> impl Iterator<Item = Block<'_>> {
    std::iter::from_fn(move || {
        let row = rows.first()?;
        Some(match row.kind {
            Kind::Hunk | Kind::Context => {
                rows = &rows[1..];
                if row.kind == Kind::Hunk {
                    Block::Hunk(row)
                } else {
                    Block::Context(row)
                }
            }
            Kind::Removed | Kind::Added => {
                let removed = rows
                    .iter()
                    .take_while(|row| row.kind == Kind::Removed)
                    .count();
                let old = &rows[..removed];
                let added = rows[removed..]
                    .iter()
                    .take_while(|row| row.kind == Kind::Added)
                    .count();
                let new = &rows[removed..removed + added];
                rows = &rows[removed + added..];
                Block::Change { old, new }
            }
        })
    })
}

struct Face {
    font: Font,
    row_h: f32,
    top: f32,
    gutter: f32,
    text: Color,
    muted: Color,
    hunk: Color,
    added: DiffShade,
    removed: DiffShade,
    modified: DiffShade,
}

impl Face {
    fn new(ui: &Ui<'_>, rows: &[Row]) -> Self {
        let t = ui.theme();
        let font = Font::mono(t.font_size_sm);
        let fonts = ui.font_system();
        let metrics = fonts.metrics(font);
        let row_h = metrics::ROW_DIFF * t.text_scale;
        let last = rows
            .iter()
            .flat_map(|row| [row.old, row.new])
            .flatten()
            .max()
            .unwrap_or(0);
        let gutter = (fonts.measure(font, &last.to_string()) + 2.0 * metrics::PAD_GUTTER)
            .max(metrics::COL_GUTTER);
        Self {
            font,
            row_h,
            top: (row_h - (metrics.ascent + metrics.descent)) / 2.0,
            gutter,
            text: t.foreground,
            muted: t.muted_foreground,
            hunk: t.muted,
            added: theme::diff_added(&t),
            removed: theme::diff_deleted(&t),
            modified: theme::diff_modified(&t),
        }
    }

    fn number(&self, p: &mut Painter<'_>, number: Option<u32>, right: f32, y: f32) {
        if let Some(number) = number {
            let text = number.to_string();
            let width = p.measure(self.font, &text);
            p.text(
                self.font,
                (right - metrics::PAD_GUTTER - width, y + self.top),
                text,
                self.muted,
            );
        }
    }
}

/// Byte ranges of consecutive visual rows in a patch line. Keep whole shaped
/// clusters together (combining marks, ligatures, and CJK fallback glyphs).
struct Wrapped<'a> {
    row: &'a Row,
    lines: Vec<Range<usize>>,
    span: Span,
}

impl<'a> Wrapped<'a> {
    fn new(row: &'a Row, span: Span, fonts: &FontSystem, font: Font, width: f32) -> Self {
        let mut lines = Vec::new();
        if fonts.measure(font, &row.text) > width {
            let mut clusters = Vec::new();
            fonts.clusters(font, &row.text, TextDirection::Ltr, |cluster| {
                clusters.push(cluster)
            });
            clusters.sort_unstable_by_key(|cluster| cluster.range.start);
            let mut first = 0;
            while first < clusters.len() {
                let mut next = first;
                let mut used = 0.0;
                let mut preferred = None;
                while let Some(cluster) = clusters.get(next) {
                    if next > first && used + cluster.width > width {
                        break;
                    }
                    // Prefer breaking a call chain at punctuation rather than
                    // splitting an identifier if the break is near the edge.
                    if next > first
                        && used >= 0.7 * width
                        && row.text[cluster.range.clone()].starts_with(['.', ' ', '('])
                    {
                        preferred = Some(next);
                    }
                    next += 1;
                    used += cluster.width;
                }
                let end = if next < clusters.len() {
                    preferred.unwrap_or(next)
                } else {
                    next
                };
                let end_byte = clusters.get(end).map_or(row.text.len(), |c| c.range.start);
                lines.push(clusters[first].range.start..end_byte);
                first = end;
            }
        } else {
            lines.push(0..row.text.len());
        }
        Self { row, lines, span }
    }

    fn height(&self, face: &Face) -> f32 {
        self.lines.len() as f32 * face.row_h
    }

    fn paint(
        &self,
        p: &mut Painter<'_>,
        face: &Face,
        code: (f32, f32),
        y: f32,
        shade: Option<DiffShade>,
    ) {
        let (x, width) = code;
        for (line, range) in self.lines.iter().enumerate() {
            let y = y + line as f32 * face.row_h;
            let text = &self.row.text[range.clone()];
            if let (Some(shade), Some((start, end))) = (shade, self.span) {
                let start = start.max(range.start);
                let end = end.min(range.end);
                if start < end {
                    let left = p
                        .measure(face.font, &self.row.text[range.start..start])
                        .min(width);
                    let right =
                        (left + p.measure(face.font, &self.row.text[start..end])).min(width);
                    if right > left {
                        p.rounded(
                            Rect::new(x + left, y + 1.0, right - left, face.row_h - 2.0),
                            metrics::WORD_RADIUS,
                            shade.word,
                        );
                    }
                }
            }
            // A fallback glyph can be wider than a very narrow column.
            if p.measure(face.font, text) <= width + 0.5 {
                p.text(face.font, (x, y + face.top), text, face.text);
            }
        }
    }
}

pub(super) fn headings(ui: &mut Ui<'_>, before: &str, after: &str) {
    let t = ui.theme();
    ui.row()
        .w_fill()
        .bg(t.surface)
        .px(metrics::PAD_X)
        .py(metrics::PAD_HEAD_Y)
        .gap(metrics::BAND_W)
        .children(|ui| {
            ui.text(before).text_sm().muted().w_fill();
            ui.text(after).text_sm().muted().w_fill();
        });
}

/// One canvas per change block, so a short side connects to a taller run
/// without adding artificial rows or covering the line-number gutters.
pub(super) fn render(ui: &mut Ui<'_>, rows: &[Row], split: bool) {
    let face = Face::new(ui, rows);
    let fonts = ui.font_system().clone();
    let width = ui.available_width();
    let band = metrics::BAND_W;
    let inset = metrics::PAD_X;
    let unified_x = 2.0 * face.gutter + metrics::COL_SIGN;
    let code_width = |w: f32| {
        if split {
            ((w - band) / 2.0 - face.gutter - 2.0 * inset).max(0.0)
        } else {
            (w - unified_x - inset).max(0.0)
        }
    };
    // Measure from the scroll area's width. The painter uses the final layout
    // bounds; the extra pixel absorbs subpixel rounding at fractional scales.
    let code = (code_width(width) - 1.0).max(1.0);
    let wrap = |row, span| Wrapped::new(row, span, &fonts, face.font, code);
    for block in blocks(rows) {
        match block {
            Block::Hunk(row) => {
                let line =
                    Wrapped::new(row, None, &fonts, face.font, (width - 2.0 * inset).max(1.0));
                ui.canvas(Sizing::FILL, line.height(&face)).paint(|p| {
                    let (w, h) = p.size();
                    p.rect(Rect::new(0.0, 0.0, w, h), face.hunk);
                    line.paint(p, &face, (inset, (w - 2.0 * inset).max(0.0)), 0.0, None);
                });
            }
            Block::Context(row) => {
                let line = wrap(row, None);
                let h = line.height(&face);
                ui.canvas(Sizing::FILL, h).paint(|p| {
                    let w = p.size().0;
                    let code = code_width(w);
                    if split {
                        let side = ((w - band) / 2.0).max(0.0);
                        let middle = side + band / 2.0;
                        p.rect(Rect::new(middle, 0.0, 1.0, h), p.theme().border);
                        face.number(p, row.old, side, 0.0);
                        face.number(p, row.new, side + band + face.gutter, 0.0);
                        line.paint(p, &face, (inset, code), 0.0, None);
                        line.paint(
                            p,
                            &face,
                            (side + band + face.gutter + inset, code),
                            0.0,
                            None,
                        );
                    } else {
                        unified_line(p, &face, &line, 0.0, code, None);
                    }
                });
            }
            Block::Change { old, new } => {
                let mut left = Vec::with_capacity(old.len());
                let mut right = Vec::with_capacity(new.len());
                for i in 0..old.len().max(new.len()) {
                    let (a, b) = (old.get(i), new.get(i));
                    let marks = match (a, b) {
                        (Some(a), Some(b)) => word_span(&a.text, &b.text),
                        _ => (None, None),
                    };
                    if let Some(row) = a {
                        left.push(wrap(row, marks.0));
                    }
                    if let Some(row) = b {
                        right.push(wrap(row, marks.1));
                    }
                }
                let height = |lines: &[Wrapped<'_>]| {
                    lines.iter().map(|line| line.height(&face)).sum::<f32>()
                };
                let (old_h, new_h) = (height(&left), height(&right));
                let h = if split {
                    old_h.max(new_h)
                } else {
                    old_h + new_h
                };
                ui.canvas(Sizing::FILL, h).paint(|p| {
                    let w = p.size().0;
                    let code = code_width(w);
                    if split {
                        let side = ((w - band) / 2.0).max(0.0);
                        let right_x = side + band;
                        let shade = match (old.is_empty(), new.is_empty()) {
                            (true, _) => face.added,
                            (_, true) => face.removed,
                            _ => face.modified,
                        };
                        let (left_top, right_top) = (
                            insertion_y(old_h, face.row_h),
                            insertion_y(new_h, face.row_h),
                        );
                        for (x, height, top) in
                            [(0.0, old_h, left_top), (right_x, new_h, right_top)]
                        {
                            if height > 0.0 {
                                p.rect(Rect::new(x, 0.0, side, height), shade.line);
                            } else {
                                p.rect(Rect::new(x, top - 0.5, side, 1.0), shade.edge);
                            }
                        }
                        ribbon(
                            p,
                            (side, right_x),
                            (left_top, left_top + old_h),
                            (right_top, right_top + new_h),
                            shade,
                        );
                        for (lines, text_x, number_end, mark_x, old_side) in [
                            (&left, inset, side, side - metrics::MARK_W, true),
                            (
                                &right,
                                right_x + face.gutter + inset,
                                right_x + face.gutter,
                                right_x,
                                false,
                            ),
                        ] {
                            let mut y = 0.0;
                            for line in lines {
                                p.rect(
                                    Rect::new(mark_x, y, metrics::MARK_W, line.height(&face)),
                                    shade.mark,
                                );
                                face.number(
                                    p,
                                    if old_side { line.row.old } else { line.row.new },
                                    number_end,
                                    y,
                                );
                                let word_shade = if old_side { face.removed } else { face.added };
                                line.paint(p, &face, (text_x, code), y, Some(word_shade));
                                y += line.height(&face);
                            }
                        }
                    } else {
                        let mut y = 0.0;
                        for (lines, shade) in [(&left, face.removed), (&right, face.added)] {
                            for line in lines {
                                let height = line.height(&face);
                                p.rect(Rect::new(0.0, y, w, height), shade.line);
                                unified_line(p, &face, line, y, code, Some(shade));
                                y += height;
                            }
                        }
                    }
                });
            }
        }
    }
}

fn unified_line(
    p: &mut Painter<'_>,
    face: &Face,
    line: &Wrapped<'_>,
    y: f32,
    width: f32,
    shade: Option<DiffShade>,
) {
    face.number(p, line.row.old, face.gutter, y);
    face.number(p, line.row.new, 2.0 * face.gutter, y);
    if let Some(shade) = shade {
        let sign = if line.row.kind == Kind::Added {
            "+"
        } else {
            "−"
        };
        p.text(
            face.font,
            (2.0 * face.gutter + 2.0, y + face.top),
            sign,
            shade.mark,
        );
    }
    line.paint(
        p,
        face,
        (2.0 * face.gutter + metrics::COL_SIGN, width),
        y,
        shade,
    );
}

fn insertion_y(height: f32, row_height: f32) -> f32 {
    if height == 0.0 { row_height / 2.0 } else { 0.0 }
}

fn ribbon(
    p: &mut Painter<'_>,
    x: (f32, f32),
    left: (f32, f32),
    right: (f32, f32),
    shade: DiffShade,
) {
    let mid = (x.0 + x.1) / 2.0;
    let mut path = Path::new();
    path.move_to(x.0, left.0)
        .cubic_to(mid, left.0, mid, right.0, x.1, right.0)
        .line_to(x.1, right.1)
        .cubic_to(mid, right.1, mid, left.1, x.0, left.1)
        .close();
    p.fill_path(&path, FillRule::NonZero, shade.line);
    for (from, to) in [(left.0, right.0), (left.1, right.1)] {
        path.clear();
        path.move_to(x.0, from)
            .cubic_to(mid, from, mid, to, x.1, to);
        p.stroke_path(&path, StrokeStyle::new(1.0), shade.edge);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,4 @@\n keep\n-out\n+in\n+extra\n tail\n";

    fn kinds(rows: &[Row]) -> Vec<&str> {
        rows.iter()
            .map(|row| match row.kind {
                Kind::Hunk => "hunk",
                Kind::Context => "ctx",
                Kind::Added => "add",
                Kind::Removed => "del",
            })
            .collect()
    }

    #[test]
    fn parse_tracks_line_numbers_across_hunks() {
        let rows = parse(PATCH, false);
        assert_eq!(kinds(&rows), ["hunk", "ctx", "del", "add", "add", "ctx"]);
        assert_eq!(rows[1].old, Some(1));
        assert_eq!(rows[1].new, Some(1));
        assert_eq!(rows[2].old, Some(2));
        assert_eq!(rows[3].new, Some(2));
        assert_eq!(rows[4].new, Some(3));
        assert_eq!(rows[5].old, Some(3));
        assert_eq!(rows[5].new, Some(4));
        assert_eq!(hunk_start("@@ -120,3 +400,4 @@ - (void)render"), (120, 400));
    }

    #[test]
    fn whitespace_only_pairs_collapse_into_context() {
        let patch = "@@ -1,1 +1,1 @@\n-same  text\n+same text\n";
        let rows = parse(patch, true);
        // The hunk header stays; everything under it folds into context.
        assert_eq!(rows[0].kind, Kind::Hunk);
        assert!(rows[1..].iter().all(|row| row.kind == Kind::Context));
    }

    #[test]
    fn real_changes_survive_the_whitespace_collapse() {
        let patch = "@@ -1,2 +1,2 @@\n-one\n-two\n+ONE\n+two\n";
        let rows = parse(patch, true);
        // "two" folds into context; "one" vs "ONE" stays a change.
        assert_eq!(
            kinds(&rows),
            ["hunk", "del", "add", "ctx"],
            "the matched pair folds; the mismatched one keeps both sides"
        );
    }

    #[test]
    fn split_keeps_unequal_runs_on_their_own_side() {
        let rows = parse(PATCH, false);
        let display: Vec<_> = blocks(&rows).collect();
        assert_eq!(display.len(), 4);
        let Block::Change { old, new } = &display[2] else {
            panic!("expected one change block");
        };
        assert_eq!(old.len(), 1);
        assert_eq!(new.len(), 2);
        assert_eq!(old[0].text, "out");
        assert_eq!(new[1].text, "extra");
        assert!(matches!(display[3], Block::Context(_)));
    }

    #[test]
    fn word_spans_mark_only_the_changed_characters() {
        let (old, new) = word_span("let value = 5;", "let value = 6;");
        assert_eq!(old, Some((12, 13)));
        assert_eq!(new, Some((12, 13)));
        // A whole-line change is covered by the line fill; no word mark.
        assert_eq!(word_span("gone", "brand new"), (None, None));
        // Equal lines mark nothing.
        assert_eq!(word_span("same", "same"), (None, None));
        assert_eq!(
            word_span("名称：旧值", "名称：新值"),
            (Some((9, 12)), Some((9, 12)))
        );
    }
}
