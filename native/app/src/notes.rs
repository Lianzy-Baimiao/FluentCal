//! Shared Markdown notes for the editor preview and task tooltips. Notes stay in the
//! existing string field, including when synced to older clients.
//! Offsets are UTF-8 byte offsets, matching Slint's TextInput selection API.

use crate::NoteRow;
use fluentcal_core::i18n::tr;
use slint::StyledText;

pub const MAX_CHARS: usize = 5000;

fn boundary(text: &str, offset: i32) -> usize {
    let mut offset = (offset.max(0) as usize).min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The list marker and the remaining content, excluding indentation.
fn list_item(line: &str) -> (&str, &str) {
    if let Some(rest) = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))
    {
        let length =
            if rest.starts_with("[ ] ") || rest.starts_with("[x] ") || rest.starts_with("[X] ") {
                6
            } else {
                2
            };
        return line.split_at(length);
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && (line[digits..].starts_with(". ") || line[digits..].starts_with(") ")) {
        return line.split_at(digits + 2);
    }
    ("", line)
}

pub fn rows(text: &str) -> Vec<NoteRow> {
    let mut offset = 0;
    let mut fence: Option<(u8, usize)> = None;
    text.split_inclusive('\n')
        .map(|raw| {
            let line = raw.trim_end_matches(['\r', '\n']);
            let trimmed = line.trim_start_matches([' ', '\t']);
            let indent = line.len() - trimmed.len();
            let delimiter = trimmed
                .as_bytes()
                .first()
                .copied()
                .filter(|c| matches!(c, b'`' | b'~'));
            let mut literal = fence.is_some();
            if let Some(delimiter) = delimiter {
                let length = trimmed.bytes().take_while(|c| *c == delimiter).count();
                if length >= 3 {
                    let tail = &trimmed[length..];
                    if let Some((opening, minimum)) = fence {
                        // A shorter fence or one followed by text is part of the example.
                        if delimiter == opening && length >= minimum && tail.trim().is_empty() {
                            fence = None;
                        }
                    } else if delimiter != b'`' || !tail.contains('`') {
                        fence = Some((delimiter, length));
                        literal = true;
                    }
                }
            }
            let (marker, content) = if literal {
                ("", line)
            } else {
                list_item(trimmed)
            };
            let checklist = marker.len() == 6 && marker.as_bytes()[2] == b'[';
            let row = NoteRow {
                body: if literal {
                    StyledText::from_plain_text(content)
                } else {
                    StyledText::from_markdown(content)
                        .unwrap_or_else(|_| StyledText::from_plain_text(content))
                },
                label: content.into(),
                prefix: if checklist {
                    "".into()
                } else if marker.len() == 2 {
                    "•".into()
                } else {
                    marker.trim().into()
                },
                indent: if literal { 0 } else { indent.min(24) as i32 },
                checklist,
                checked: checklist && matches!(marker.as_bytes()[3], b'x' | b'X'),
                offset: (offset + indent + 3) as i32,
            };
            offset += raw.len();
            row
        })
        .collect()
}

/// Only a checkbox produced by the current preview can be changed, never a similar string
/// inside a fenced code example. Replacing one ASCII byte preserves every other character.
pub fn toggle(text: &str, offset: i32) -> Option<String> {
    let row = rows(text)
        .into_iter()
        .find(|r| r.checklist && r.offset == offset)?;
    let mut result = text.to_owned();
    let offset = offset as usize;
    result.replace_range(offset..offset + 1, if row.checked { " " } else { "x" });
    Some(result)
}

pub struct Formatted {
    pub text: String,
    pub anchor: i32,
    pub cursor: i32,
}

fn has_style(before: &str, after: &str, marker: &str) -> bool {
    let symbol = marker.as_bytes()[0];
    let left = before.bytes().rev().take_while(|b| *b == symbol).count();
    let right = after.bytes().take_while(|b| *b == symbol).count();
    if marker == "*" {
        left % 2 == 1 && right % 2 == 1
    } else {
        left >= marker.len() && right >= marker.len()
    }
}

fn unstyled<'a>(body: &'a str, marker: &str) -> Option<&'a str> {
    let symbol = marker.chars().next().unwrap();
    let left = body.len() - body.trim_start_matches(symbol).len();
    let right = body.len() - body.trim_end_matches(symbol).len();
    (left + right <= body.len() && has_style(&body[..left], &body[body.len() - right..], marker))
        .then(|| &body[marker.len()..body.len() - marker.len()])
}

fn longest_backticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

fn unstyled_code(body: &str) -> Option<&str> {
    let left = body.bytes().take_while(|c| *c == b'`').count();
    let right = body.bytes().rev().take_while(|c| *c == b'`').count();
    if left == 0 || left != right || left + right > body.len() {
        return None;
    }
    let inner = &body[left..body.len() - right];
    if inner.split(|c| c != '`').any(|run| run.len() == left) {
        return None;
    }
    // Markdown removes one padding space at each end of a code span (unless all spaces).
    Some(
        if inner.starts_with(' ') && inner.ends_with(' ') && !inner.bytes().all(|c| c == b' ') {
            &inner[1..inner.len() - 1]
        } else {
            inner
        },
    )
}

fn code_style(body: &str) -> (String, usize) {
    if let Some(plain) = unstyled_code(body) {
        return (plain.to_owned(), 0);
    }
    let marker = "`".repeat(longest_backticks(body) + 1);
    let padding = if body.starts_with('`') || body.ends_with('`') {
        " "
    } else {
        ""
    };
    (
        format!("{marker}{padding}{body}{padding}{marker}"),
        marker.len() + padding.len(),
    )
}

fn code_surrounding(before: &str, body: &str, after: &str) -> Option<usize> {
    for padding in [0, 1] {
        let (before, after) = if padding == 1 {
            let (Some(before), Some(after)) = (before.strip_suffix(' '), after.strip_prefix(' '))
            else {
                continue;
            };
            (before, after)
        } else {
            (before, after)
        };
        let left = before.bytes().rev().take_while(|c| *c == b'`').count();
        let right = after.bytes().take_while(|c| *c == b'`').count();
        if left > 0 && left == right && !body.split(|c| c != '`').any(|run| run.len() == left) {
            return Some(left + padding);
        }
    }
    None
}

fn format_lines(text: &str, marker: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| {
            let content = line.trim_start();
            let leading = line.len() - line.trim_start().len();
            let (list, body) = list_item(content);
            let body_start = body.len() - body.trim_start().len();
            let trimmed = body.trim();
            if trimmed.is_empty() {
                return line.to_owned();
            }
            let styled = if marker == "`" {
                code_style(trimmed).0
            } else if let Some(plain) = unstyled(trimmed, marker) {
                plain.to_owned()
            } else {
                format!("{marker}{trimmed}{marker}")
            };
            format!(
                "{}{list}{}{styled}{}",
                &line[..leading],
                &body[..body_start],
                &body[body_start + trimmed.len()..]
            )
        })
        .collect()
}

pub fn format(text: &str, action: &str, anchor: i32, cursor: i32) -> Option<Formatted> {
    let a = boundary(text, anchor);
    let b = boundary(text, cursor);
    let (mut start, mut end) = (a.min(b), a.max(b));
    let (replacement, selection_start, selection_end) = match action {
        "bold" | "italic" | "code" => {
            let marker = match action {
                "bold" => "**",
                "italic" => "*",
                _ => "`",
            };
            if text[start..end].contains('\n') {
                let replacement = format_lines(&text[start..end], marker);
                let length = replacement.len();
                (replacement, start, start + length)
            } else {
                if start != end {
                    // Markdown emphasis cannot include surrounding whitespace. Keep it and
                    // any selected list marker outside the style, including for one line.
                    start += text[start..end].len() - text[start..end].trim_start().len();
                    if text[..start].rsplit('\n').next().unwrap().trim().is_empty() {
                        start += list_item(&text[start..end]).0.len();
                        start += text[start..end].len() - text[start..end].trim_start().len();
                    }
                    end -= text[start..end].len() - text[start..end].trim_end().len();
                    if start == end {
                        return Some(Formatted {
                            text: text.to_owned(),
                            anchor: a as i32,
                            cursor: b as i32,
                        });
                    }
                }
                if action == "code" {
                    if let Some(edge) =
                        code_surrounding(&text[..start], &text[start..end], &text[end..])
                    {
                        let content = text[start..end].to_owned();
                        start -= edge;
                        end += edge;
                        let length = content.len();
                        (content, start, start + length)
                    } else {
                        let content = if start == end {
                            tr("文本")
                        } else {
                            &text[start..end]
                        };
                        let (replacement, padding) = code_style(content);
                        let length = if padding == 0 {
                            replacement.len()
                        } else {
                            content.len()
                        };
                        (replacement, start + padding, start + padding + length)
                    }
                } else if has_style(&text[..start], &text[end..], marker) {
                    let content = text[start..end].to_owned();
                    start -= marker.len();
                    end += marker.len();
                    let length = content.len();
                    (content, start, start + length)
                } else if let Some(plain) = unstyled(&text[start..end], marker) {
                    (plain.to_owned(), start, start + plain.len())
                } else {
                    let content = if start == end {
                        tr("文本")
                    } else {
                        &text[start..end]
                    };
                    (
                        format!("{marker}{content}{marker}"),
                        start + marker.len(),
                        start + marker.len() + content.len(),
                    )
                }
            }
        }
        "bullet" | "number" | "check" => {
            start = text[..start].rfind('\n').map_or(0, |n| n + 1);
            if end > start && text[..end].ends_with('\n') {
                end -= 1;
            } else {
                end = text[end..].find('\n').map_or(text.len(), |n| end + n);
            }
            let replacement = text[start..end]
                .split('\n')
                .enumerate()
                .map(|(i, line)| {
                    let content = line.trim_start_matches([' ', '\t']);
                    let indent = &line[..line.len() - content.len()];
                    let (old_marker, content) = list_item(content);
                    let marker = match action {
                        "bullet" => "- ".to_owned(),
                        "number" => format!("{}. ", i + 1),
                        _ if old_marker.len() == 6 && old_marker.as_bytes()[2] == b'[' => {
                            old_marker.to_owned()
                        }
                        _ => "- [ ] ".to_owned(),
                    };
                    format!("{indent}{marker}{content}")
                })
                .collect::<Vec<_>>()
                .join("\n");
            let length = replacement.len();
            (replacement, start, start + length)
        }
        _ => return None,
    };
    let mut result = text.to_owned();
    result.replace_range(start..end, &replacement);
    if result.chars().count() > MAX_CHARS {
        return None;
    }
    Some(Formatted {
        text: result,
        anchor: selection_start as i32,
        cursor: selection_end as i32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_chinese_selection_and_toggling_preserve_surrounding_text() {
        let text = "前缀😀需要加粗\r\n末尾";
        let formatted = format(text, "bold", 10, 22).unwrap();
        assert_eq!(formatted.text, "前缀😀**需要加粗**\r\n末尾");
        let restored = format(&formatted.text, "bold", formatted.anchor, formatted.cursor).unwrap();
        assert_eq!(restored.text, text);
        assert!(format(&"中".repeat(MAX_CHARS), "bold", 0, 0).is_none());
    }

    #[test]
    fn lists_preserve_indentation_crlf_and_unselected_lines() {
        let text = "开头\r\n  - 甲\r\n  2. 乙\r\n结尾";
        let start = text.find("甲").unwrap() as i32;
        let end = text.find("结尾").unwrap() as i32;
        assert_eq!(
            format(text, "check", start, end).unwrap().text,
            "开头\r\n  - [ ] 甲\r\n  - [ ] 乙\r\n结尾"
        );
    }

    #[test]
    fn bold_and_italic_compose_and_multiline_lists_remain_lists() {
        let bold = format("中文", "bold", 0, 6).unwrap();
        let both = format(&bold.text, "italic", bold.anchor, bold.cursor).unwrap();
        assert_eq!(both.text, "***中文***");
        let italic = format(&both.text, "bold", both.anchor, both.cursor).unwrap();
        assert_eq!(italic.text, "*中文*");
        let source = "- [ ] 中文\r\n- 第二行\n";
        let bold = format(source, "bold", 0, source.len() as i32).unwrap();
        assert_eq!(bold.text, "- [ ] **中文**\r\n- **第二行**\n");
        assert_eq!(
            format(&bold.text, "bold", bold.anchor, bold.cursor)
                .unwrap()
                .text,
            source
        );
        let spaced = "  - [ ]  中文 \r\n- [ ] \n  2. 第二行\n";
        assert_eq!(
            format(spaced, "bold", 0, spaced.len() as i32).unwrap().text,
            "  - [ ]  **中文** \r\n- [ ] \n  2. **第二行**\n"
        );
    }

    #[test]
    fn single_line_styles_keep_whitespace_and_checklist_markers_outside() {
        for source in [" 中文 ", "- [ ] 中文", "  - [X]  中文 \r", "2. 中文"] {
            let bold = format(source, "bold", 0, source.len() as i32).unwrap();
            assert_eq!(bold.text, source.replace("中文", "**中文**"));
            assert_eq!(
                format(&bold.text, "bold", bold.anchor, bold.cursor)
                    .unwrap()
                    .text,
                source
            );
        }
        let source = "- [ ] **中文**";
        assert_eq!(
            format(source, "bold", 0, source.len() as i32).unwrap().text,
            "- [ ] 中文"
        );
        let bold = format("- [ ] 中文", "bold", 0, 12).unwrap();
        assert!(rows(&bold.text)[0].checklist);
        assert_eq!(format("  \t", "bold", 0, 3).unwrap().text, "  \t");
        assert_eq!(format("- [ ] ", "bold", 0, 6).unwrap().text, "- [ ] ");
    }

    #[test]
    fn only_checklist_markers_are_interactive() {
        let text = "旧备注\r\n  - [ ] 中文😀\r\n+ [X] 第二项\n```text\n- [ ] 示例\n```";
        let checks: Vec<_> = rows(text).into_iter().filter(|r| r.checklist).collect();
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].label, "中文😀");
        let checked = toggle(text, checks[0].offset).unwrap();
        assert_eq!(checked, text.replacen("[ ]", "[x]", 1));
        assert_eq!(toggle(&checked, checks[0].offset).unwrap(), text);
        assert!(toggle(text, text.find("示例").unwrap() as i32 - 3).is_none());
    }

    #[test]
    fn code_fences_only_close_with_matching_length_and_no_trailing_text() {
        for source in [
            "````markdown\n```\n- [ ] 示例\n````\n- [ ] 真正清单",
            "```text\n```not-a-close\n- [ ] 示例\n```\n- [ ] 真正清单",
            "~~~~text\n~~~\n- [ ] 示例\n~~~~~  \n- [ ] 真正清单",
            "```text\n~~~\n- [ ] 示例\n```\n- [ ] 真正清单",
        ] {
            let checks: Vec<_> = rows(source).into_iter().filter(|r| r.checklist).collect();
            assert_eq!(checks.len(), 1, "{source}");
            assert_eq!(checks[0].label, "真正清单");
            assert!(toggle(source, source.find("示例").unwrap() as i32 - 3).is_none());
            assert_eq!(
                toggle(source, checks[0].offset).unwrap(),
                source.replace("[ ] 真正清单", "[x] 真正清单")
            );
        }
        assert!(rows("```text\n- [ ] 未闭合示例")
            .iter()
            .all(|r| !r.checklist));
        assert!(rows("```invalid`info\n- [ ] 正常清单")[1].checklist);
    }

    #[test]
    fn inline_code_handles_literal_backticks_and_round_trips_both_selections() {
        for source in ["a`b", "`开头", "结尾`", "a``b", "```", "a`b``c"] {
            let formatted = format(source, "code", 0, source.len() as i32).unwrap();
            assert!(
                StyledText::from_markdown(&formatted.text).is_ok(),
                "{}",
                formatted.text
            );
            assert_eq!(
                &formatted.text[formatted.anchor as usize..formatted.cursor as usize],
                source
            );
            assert_eq!(
                format(&formatted.text, "code", formatted.anchor, formatted.cursor)
                    .unwrap()
                    .text,
                source
            );
            assert_eq!(
                format(&formatted.text, "code", 0, formatted.text.len() as i32)
                    .unwrap()
                    .text,
                source
            );
        }
        assert_eq!(format("a`b", "code", 0, 3).unwrap().text, "``a`b``");
        assert_eq!(format("`开头", "code", 0, 7).unwrap().text, "`` `开头 ``");
        assert_eq!(format("`a``b`", "code", 0, 6).unwrap().text, "a``b");
        let source = "前缀 a`b 尾部";
        let start = source.find("a`b").unwrap() as i32;
        let formatted = format(source, "code", start, start + 3).unwrap();
        assert_eq!(formatted.text, "前缀 ``a`b`` 尾部");
        assert_eq!(
            format(&formatted.text, "code", formatted.anchor, formatted.cursor)
                .unwrap()
                .text,
            source
        );
    }

    #[test]
    fn multiline_inline_code_preserves_list_markers_and_crlf() {
        let source = "- [ ] a`b\r\n- 尾`\n";
        let formatted = format(source, "code", 0, source.len() as i32).unwrap();
        assert_eq!(formatted.text, "- [ ] ``a`b``\r\n- `` 尾` ``\n");
        assert_eq!(
            format(&formatted.text, "code", formatted.anchor, formatted.cursor)
                .unwrap()
                .text,
            source
        );
    }

    #[test]
    fn checklist_format_keeps_completed_items_when_extending_a_list() {
        let source = "  + [X] 已完成\r\n* [x] 小写完成\n- [ ] 未完成\n普通行\n1. 编号行";
        let formatted = format(source, "check", 0, source.len() as i32).unwrap();
        assert_eq!(
            formatted.text,
            "  + [X] 已完成\r\n* [x] 小写完成\n- [ ] 未完成\n- [ ] 普通行\n- [ ] 编号行"
        );
        assert_eq!(
            format(&formatted.text, "check", formatted.anchor, formatted.cursor)
                .unwrap()
                .text,
            formatted.text
        );
        let checks: Vec<_> = rows(&formatted.text)
            .into_iter()
            .filter(|r| r.checklist)
            .collect();
        assert_eq!(
            checks.iter().map(|r| r.checked).collect::<Vec<_>>(),
            [true, true, false, false, false]
        );
    }
}
