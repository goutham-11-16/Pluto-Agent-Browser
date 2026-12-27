//! Embedded ultra-lightweight Pluto browser UI assets (~35 KB uncompressed, zero JS frameworks).
//! Combines `gelenmedya/rustyfiles` Liquid Glass material aesthetics with Pluto's vector emblem,
//! onboarding flow, settings, Brave-compatible Shields inspector, protection center, and vault.

pub const PLUTO_LOGO_SVG: &str = include_str!("../../../assets/pluto-logo.svg");
pub const PLUTO_MARK_SVG: &str = include_str!("../../../assets/pluto-mark.svg");
pub const STYLES_CSS: &str = include_str!("../web/styles.css");
pub const APP_JS: &str = include_str!("../web/app.js");
pub const INDEX_HTML: &str = include_str!("../web/index.html");

/// Build a self-contained single-file HTML document with CSS, SVG mark, JS, and optional
/// session API token injected directly (used by both native WebView and standalone preview).
pub fn render_shell_html(initial_state_json: &str, api_token: &str, standalone_demo: bool) -> String {
    let safe_state = initial_state_json.replace("</script>", "<\\/script>");
    let bootstrap = format!(
        "<script>window.__PLUTO_BOOTSTRAP__={{state:{safe_state},token:\"{api_token}\",demo:{standalone_demo}}};</script>"
    );
    INDEX_HTML
        .replace("/*__PLUTO_CSS__*/", STYLES_CSS)
        .replace("<!--__PLUTO_MARK__-->", PLUTO_MARK_SVG)
        .replace("<!--__PLUTO_LOGO__-->", PLUTO_LOGO_SVG)
        .replace("<!--__PLUTO_BOOTSTRAP__-->", &bootstrap)
        .replace("/*__PLUTO_JS__*/", APP_JS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_complete_self_contained_shell() {
        let html = render_shell_html("{\"name\":\"Pluto\"}", "tok123", true);
        assert!(html.contains("Pluto"));
        assert!(html.contains("--pluto-accent"));
        assert!(html.contains("tok123"));
        assert!(!html.contains("/*__PLUTO_CSS__*/"));
        assert!(!html.contains("/*__PLUTO_JS__*/"));
        assert!(html.len() < 96_000, "UI shell must remain ultra-lightweight");
    }
}
