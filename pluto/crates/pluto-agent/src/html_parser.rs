//! Ultra-lightweight, zero-dependency HTML → Accessibility Tree (`@eN`) parser.
//!
//! Converts real web pages into compact `vercel-labs/agent-browser` style snapshots:
//! - Strips `<script>`, `<style>`, `<noscript>`, `<svg>`, HTML comments
//! - Extracts `<title>`, headings (`h1`–`h6`), links (`<a href>`), buttons (`<button>`),
//!   inputs (`<input>` with `type="password"` / OTP / card auto-redaction!), `<textarea>`,
//!   `<select>`, and readable text snippets
//! - Automatically flags CAPTCHA / reCAPTCHA / Turnstile / "verify you are human" elements
//!   with `[HUMAN_GATE]` so AI agents always pause cleanly for the user.

use crate::snapshot::{A11yNode, PageSnapshot, is_human_gate_label, is_sensitive_label};

/// Parse raw HTML into a compact `PageSnapshot` with sequential `e1`, `e2`, ... refs.
pub fn parse_html_snapshot(url: &str, html: &str, blocked_on_page: u64) -> PageSnapshot {
    let cleaned = strip_ignored_blocks(html);
    let title = extract_first_tag_text(&cleaned, "title")
        .map(|t| decode_entities(&t).trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| pluto_core::pluto_shields::extract_host(url));

    let mut nodes: Vec<A11yNode> = Vec::new();
    let mut ref_idx = 1usize;
    let bytes = cleaned.as_bytes();
    let mut pos = 0usize;

    while pos < bytes.len() && nodes.len() < 200 {
        let Some(lt_rel) = cleaned[pos..].find('<') else {
            break;
        };
        let lt = pos + lt_rel;
        let Some(gt_rel) = cleaned[lt..].find('>') else {
            break;
        };
        let gt = lt + gt_rel;
        let raw_tag = cleaned[lt + 1..gt].trim();
        pos = gt + 1;

        if raw_tag.is_empty() || raw_tag.starts_with('/') || raw_tag.starts_with('!') || raw_tag.starts_with('?') {
            continue;
        }
        let self_closing = raw_tag.ends_with('/');
        let tag_body = raw_tag.trim_end_matches('/').trim();
        let (tag_name_raw, attrs) = match tag_body.find(|c: char| c.is_ascii_whitespace()) {
            Some(idx) => (&tag_body[..idx], &tag_body[idx..]),
            None => (tag_body, ""),
        };
        let tag = tag_name_raw.to_ascii_lowercase();

        match tag.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag.as_bytes()[1] - b'0';
                if let Some((inner, next_pos)) = read_until_close(&cleaned, pos, &tag) {
                    let text = normalize_ws(&decode_entities(&strip_tags(&inner)));
                    if !text.is_empty() {
                        nodes.push(A11yNode {
                            ref_id: None,
                            role: "heading".to_string(),
                            name: text,
                            value: None,
                            selector: tag.clone(),
                            interactive: false,
                            sensitive: false,
                            human_gate: false,
                            level: Some(level),
                        });
                    }
                    pos = next_pos;
                }
            }
            "a" => {
                let href = extract_attr(attrs, "href").map(|h| resolve_href(url, &decode_entities(&h)));
                let aria = extract_attr(attrs, "aria-label").map(|s| decode_entities(&s));
                if let Some((inner, next_pos)) = read_until_close(&cleaned, pos, "a") {
                    let label = aria
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| normalize_ws(&decode_entities(&strip_tags(&inner))));
                    if !label.is_empty() && href.as_deref() != Some("#") {
                        let selector = extract_attr(attrs, "id")
                            .map(|id| format!("#{id}"))
                            .or_else(|| href.as_ref().map(|h| format!("a[href=\"{h}\"]")))
                            .unwrap_or_else(|| "a".to_string());
                        let human_gate = is_human_gate_label(&label) || is_human_gate_label(&selector);
                        nodes.push(A11yNode {
                            ref_id: Some(format!("e{ref_idx}")),
                            role: "link".to_string(),
                            name: truncate_label(&label, 90),
                            value: href,
                            selector,
                            interactive: true,
                            sensitive: false,
                            human_gate,
                            level: None,
                        });
                        ref_idx += 1;
                    }
                    pos = next_pos;
                }
            }
            "button" => {
                let aria = extract_attr(attrs, "aria-label").map(|s| decode_entities(&s));
                if let Some((inner, next_pos)) = read_until_close(&cleaned, pos, "button") {
                    let label = aria
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| normalize_ws(&decode_entities(&strip_tags(&inner))));
                    if !label.is_empty() {
                        let selector = extract_attr(attrs, "id")
                            .map(|id| format!("#{id}"))
                            .unwrap_or_else(|| "button".to_string());
                        let human_gate = is_human_gate_label(&label) || is_human_gate_label(&selector);
                        nodes.push(A11yNode {
                            ref_id: Some(format!("e{ref_idx}")),
                            role: "button".to_string(),
                            name: truncate_label(&label, 80),
                            value: None,
                            selector,
                            interactive: true,
                            sensitive: false,
                            human_gate,
                            level: None,
                        });
                        ref_idx += 1;
                    }
                    pos = next_pos;
                }
            }
            "input" => {
                let itype = extract_attr(attrs, "type")
                    .unwrap_or_else(|| "text".to_string())
                    .to_ascii_lowercase();
                if itype == "hidden" {
                    continue;
                }
                let name = extract_attr(attrs, "aria-label")
                    .or_else(|| extract_attr(attrs, "placeholder"))
                    .or_else(|| extract_attr(attrs, "name"))
                    .or_else(|| extract_attr(attrs, "id"))
                    .map(|s| decode_entities(&s))
                    .unwrap_or_else(|| itype.clone());
                let selector = extract_attr(attrs, "id")
                    .map(|id| format!("#{id}"))
                    .or_else(|| extract_attr(attrs, "name").map(|n| format!("input[name=\"{n}\"]")))
                    .unwrap_or_else(|| format!("input[type=\"{itype}\"]"));
                let role = match itype.as_str() {
                    "submit" | "button" | "reset" => "button",
                    "checkbox" => "checkbox",
                    "radio" => "radio",
                    _ => "textbox",
                };
                let value = if itype == "password" {
                    None
                } else {
                    extract_attr(attrs, "value").map(|v| decode_entities(&v))
                };
                let sensitive = itype == "password" || is_sensitive_label(&name) || is_sensitive_label(&selector);
                let human_gate = is_human_gate_label(&name) || is_human_gate_label(&selector);
                nodes.push(A11yNode {
                    ref_id: Some(format!("e{ref_idx}")),
                    role: role.to_string(),
                    name: truncate_label(&name, 80),
                    value,
                    selector,
                    interactive: true,
                    sensitive,
                    human_gate,
                    level: None,
                });
                ref_idx += 1;
                let _ = self_closing;
            }
            "textarea" => {
                let name = extract_attr(attrs, "aria-label")
                    .or_else(|| extract_attr(attrs, "placeholder"))
                    .or_else(|| extract_attr(attrs, "name"))
                    .unwrap_or_else(|| "Text area".to_string());
                let selector = extract_attr(attrs, "id")
                    .map(|id| format!("#{id}"))
                    .unwrap_or_else(|| "textarea".to_string());
                let inner = if self_closing {
                    String::new()
                } else if let Some((txt, next_pos)) = read_until_close(&cleaned, pos, "textarea") {
                    pos = next_pos;
                    normalize_ws(&decode_entities(&txt))
                } else {
                    String::new()
                };
                let sensitive = is_sensitive_label(&name);
                nodes.push(A11yNode {
                    ref_id: Some(format!("e{ref_idx}")),
                    role: "textbox".to_string(),
                    name: truncate_label(&name, 80),
                    value: if inner.is_empty() { None } else { Some(inner) },
                    selector,
                    interactive: true,
                    sensitive,
                    human_gate: false,
                    level: None,
                });
                ref_idx += 1;
            }
            "select" => {
                let name = extract_attr(attrs, "aria-label")
                    .or_else(|| extract_attr(attrs, "name"))
                    .or_else(|| extract_attr(attrs, "id"))
                    .unwrap_or_else(|| "Select".to_string());
                let selector = extract_attr(attrs, "id")
                    .map(|id| format!("#{id}"))
                    .unwrap_or_else(|| "select".to_string());
                if let Some((_, next_pos)) = read_until_close(&cleaned, pos, "select") {
                    pos = next_pos;
                }
                nodes.push(A11yNode {
                    ref_id: Some(format!("e{ref_idx}")),
                    role: "combobox".to_string(),
                    name: truncate_label(&name, 80),
                    value: None,
                    selector,
                    interactive: true,
                    sensitive: false,
                    human_gate: false,
                    level: None,
                });
                ref_idx += 1;
            }
            "div" | "iframe" => {
                let combined = attrs.to_ascii_lowercase();
                if combined.contains("recaptcha")
                    || combined.contains("hcaptcha")
                    || combined.contains("turnstile")
                    || combined.contains("cf-challenge")
                {
                    nodes.push(A11yNode {
                        ref_id: Some(format!("e{ref_idx}")),
                        role: "region".to_string(),
                        name: "Human verification challenge (CAPTCHA)".to_string(),
                        value: None,
                        selector: tag,
                        interactive: true,
                        sensitive: false,
                        human_gate: true,
                        level: None,
                    });
                    ref_idx += 1;
                }
            }
            _ => {}
        }
    }

    PageSnapshot {
        url: url.to_string(),
        title,
        nodes,
        blocked_on_page,
    }
}

/// Extract clean human-readable plain text from HTML (Reader Mode / AI context).
pub fn extract_readable_text(html: &str, max_chars: usize) -> String {
    let cleaned = strip_ignored_blocks(html);
    let plain = normalize_ws(&decode_entities(&strip_tags(&cleaned)));
    truncate_label(&plain, max_chars)
}

fn strip_ignored_blocks(html: &str) -> String {
    let mut out = html.to_string();
    // Remove HTML comments.
    while let Some(s) = out.find("<!--") {
        let end = out[s..].find("-->").map(|e| s + e + 3).unwrap_or(out.len());
        out.replace_range(s..end, " ");
    }
    for tag in ["script", "style", "noscript", "svg"] {
        loop {
            let lower = out.to_ascii_lowercase();
            let open_pat = format!("<{tag}");
            let Some(start) = lower.find(&open_pat) else {
                break;
            };
            let after_name = start + open_pat.len();
            if let Some(ch) = lower.as_bytes().get(after_name)
                && !matches!(ch, b'>' | b' ' | b'\n' | b'\r' | b'\t' | b'/')
            {
                break;
            }
            let close_pat = format!("</{tag}>");
            let end = lower[start..]
                .find(&close_pat)
                .map(|e| start + e + close_pat.len())
                .unwrap_or(out.len());
            out.replace_range(start..end, " ");
        }
    }
    out
}

fn extract_first_tag_text(html: &str, tag: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find(&format!("<{tag}"))?;
    let open_end = lower[start..].find('>')? + start + 1;
    let close = lower[open_end..].find(&format!("</{tag}>"))? + open_end;
    Some(html[open_end..close].to_string())
}

fn read_until_close(html: &str, start: usize, tag: &str) -> Option<(String, usize)> {
    let lower = html[start..].to_ascii_lowercase();
    let close_pat = format!("</{tag}");
    let rel = lower.find(&close_pat)?;
    let close_end_rel = lower[rel..].find('>')?;
    Some((html[start..start + rel].to_string(), start + rel + close_end_rel + 1))
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let nb = name.as_bytes();
    let mut i = 0usize;
    while i + nb.len() < bytes.len() {
        if &bytes[i..i + nb.len()] == nb {
            let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace();
            let after = attrs[i + nb.len()..].trim_start();
            if prev_ok && let Some(val_part) = after.strip_prefix('=') {
                let v = val_part.trim_start();
                if let Some(q) = v.chars().next()
                    && (q == '"' || q == '\'')
                {
                    let rest = &v[1..];
                    let end = rest.find(q)?;
                    return Some(rest[..end].to_string());
                } else {
                    let end = v.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(v.len());
                    return Some(v[..end].to_string());
                }
            }
        }
        i += 1;
    }
    None
}

fn resolve_href(base_url: &str, href: &str) -> String {
    let h = href.trim();
    if h.starts_with("http://") || h.starts_with("https://") || h.starts_with("pluto://") {
        return h.to_string();
    }
    if h.starts_with("//") {
        return format!("https:{h}");
    }
    if h.starts_with('/')
        && let Some((scheme, rest)) = base_url.split_once("://")
    {
        let host = rest.split('/').next().unwrap_or("");
        return format!("{scheme}://{host}{h}");
    }
    h.to_string()
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
