//! This computer's keyboard layout, for the session to use: GDK knows the
//! layouts by their names ("German", "French (AZERTY)"), which
//! xkeyboard-config's rules file turns into XKB codes ("de",
//! "fr+azerty").
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::sync::OnceLock;

use gtk::prelude::*;
use gtk::gdk;

const RULES: [&str; 2] = ["/usr/share/X11/xkb/rules/evdev.xml", "/usr/share/X11/xkb/rules/base.xml"];

/// The keyboard, whose layout changes are worth watching (GTK 4.18 and
/// newer tell its layouts; the properties are looked up by name, so older
/// ones still run the client).
pub fn keyboard() -> Option<gdk::Device> {
    let kb = gdk::Display::default()?.default_seat()?.keyboard()?;
    (kb.find_property("layout-names").is_some() && kb.find_property("active-layout-index").is_some()).then_some(kb)
}

/// The layout in use now, as an XKB code.
pub fn current() -> Option<String> {
    let kb = keyboard()?;
    let names: Vec<String> = kb.property("layout-names");
    let index: i32 = kb.property("active-layout-index");
    let name = names.get(usize::try_from(index).ok()?)?;
    let code = codes().get(name).cloned();
    if crate::ui::trace() {
        eprintln!("keyboard layout: {name} → {code:?}");
    }
    code
}

fn codes() -> &'static HashMap<String, String> {
    static CODES: OnceLock<HashMap<String, String>> = OnceLock::new();
    CODES.get_or_init(|| RULES.iter().find_map(|p| std::fs::read_to_string(p).ok()).map(|x| parse_rules(&x)).unwrap_or_default())
}

/// Description → code, for every layout and variant of a rules file.
fn parse_rules(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for layout in blocks(xml, "layout") {
        // The layout's own item comes before its variant list.
        let head = layout.split("<variantList>").next().unwrap_or("");
        let (Some(code), Some(desc)) = (tag(head, "name"), tag(head, "description")) else { continue };
        map.entry(desc).or_insert_with(|| code.clone());
        for variant in blocks(layout, "variant") {
            if let (Some(v), Some(d)) = (tag(variant, "name"), tag(variant, "description")) {
                map.entry(d).or_insert_with(|| format!("{code}+{v}"));
            }
        }
    }
    map
}

/// The insides of each <name>…</name> (not nested in each other).
fn blocks<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        let Some(j) = after.find(&close) else { break };
        out.push(&after[..j]);
        rest = &after[j + close.len()..];
    }
    out
}

/// The first <name>…</name>'s text, entities decoded.
fn tag(text: &str, name: &str) -> Option<String> {
    let t = blocks(text, name).into_iter().next()?.trim();
    Some(t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        let xml = r#"<xkbConfigRegistry><layoutList>
          <layout><configItem><name>us</name><shortDescription>en</shortDescription>
            <description>English (US)</description></configItem>
            <variantList><variant><configItem><name>intl</name>
              <description>English (US, intl., with dead keys)</description></configItem></variant></variantList></layout>
          <layout><configItem><name>fr</name><description>French</description></configItem>
            <variantList><variant><configItem><name>azerty</name><description>French (AZERTY)</description></configItem></variant>
            <variant><configItem><name>bepo</name><description>French (B&#201;PO) &amp; more</description></configItem></variant></variantList></layout>
          <layout><configItem><name>de</name><description>German</description></configItem></layout>
        </layoutList></xkbConfigRegistry>"#;
        let m = parse_rules(xml);
        assert_eq!(m["English (US)"], "us");
        assert_eq!(m["English (US, intl., with dead keys)"], "us+intl");
        assert_eq!(m["French"], "fr");
        assert_eq!(m["French (AZERTY)"], "fr+azerty");
        assert_eq!(m["German"], "de");
        assert!(m.contains_key("French (B&#201;PO) & more"));
    }

    #[test]
    fn system_rules() {
        let Some(xml) = RULES.iter().find_map(|p| std::fs::read_to_string(p).ok()) else { return };
        let m = parse_rules(&xml);
        assert_eq!(m.get("German").map(String::as_str), Some("de"));
        assert_eq!(m.get("English (US)").map(String::as_str), Some("us"));
    }
}
