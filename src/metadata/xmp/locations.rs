//! Writing the structured `Iptc4xmpExt:LocationCreated` / `Iptc4xmpExt:LocationShown` lists the
//! way SwiftUI's `XMPDataBuilder.applyLocations` + `encodeLocation` do: empty entries are dropped,
//! an empty list removes the property, and each entry keeps the fields of the existing item at its
//! position that this app does not model (`LocationId`, `LocationName`, `WorldRegion`,
//! `exif:GPS*`, third-party fields).
//!
//! The app models five fields per location ([`LocationInfo`]); the reader skips items where all
//! five are empty. So existing items without any of them are re-emitted untouched in place, and
//! the model's entries line up with the remaining items in order.

use super::{NS_IPTC_EXT, NsStack, escape_xml, push_attr};
use crate::metadata::model::LocationInfo;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// One element of the existing packet, kept with its source text so unmodeled fields are
/// re-emitted as they were written.
struct Elem {
    /// The start tag's contents as written: name and attributes.
    start_raw: String,
    qname: String,
    local: String,
    attrs: Vec<Attr>,
    children: Vec<Node>,
}

enum Node {
    Elem(Elem),
    /// Source text (escaped as written) and its decoded value.
    Text { raw: String, decoded: String },
}

struct Attr {
    qname: String,
    local: String,
    value: String,
}

impl Elem {
    fn from_start(e: &BytesStart<'_>, ns: &NsStack) -> Self {
        let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
        let local = ns.resolve_uri(&qname).1.to_string();
        let attrs = e
            .attributes()
            .flatten()
            .map(|a| {
                let qname = String::from_utf8_lossy(a.key.as_ref()).to_string();
                let value = a
                    .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).to_string());
                let local = qname.rsplit(':').next().unwrap_or(&qname).to_string();
                Attr { qname, local, value }
            })
            .collect();
        Self {
            start_raw: String::from_utf8_lossy(e.as_ref()).to_string(),
            qname,
            local,
            attrs,
            children: Vec::new(),
        }
    }

    fn child_elems(&self) -> impl Iterator<Item = &Elem> {
        self.children.iter().filter_map(|n| match n {
            Node::Elem(e) => Some(e),
            Node::Text { .. } => None,
        })
    }

    fn is_rdf(&self, local: &str) -> bool {
        self.local == local && self.qname.split_once(':').is_some_and(|(p, _)| p == "rdf")
    }

    fn is_resource(&self) -> bool {
        self.attrs
            .iter()
            .any(|a| a.qname == "rdf:parseType" && a.value == "Resource")
    }

    /// The element's text when it has no child elements (a simple field).
    fn simple_text(&self) -> Option<String> {
        let mut text = String::new();
        for child in &self.children {
            match child {
                Node::Elem(_) => return None,
                Node::Text { decoded, .. } => text.push_str(decoded),
            }
        }
        Some(text)
    }

    fn serialize(&self, out: &mut String) {
        if self.children.is_empty() {
            out.push('<');
            out.push_str(&self.start_raw);
            out.push_str("/>");
            return;
        }
        out.push('<');
        out.push_str(&self.start_raw);
        out.push('>');
        for child in &self.children {
            match child {
                Node::Elem(e) => e.serialize(out),
                Node::Text { raw, .. } => out.push_str(raw),
            }
        }
        out.push_str("</");
        out.push_str(&self.qname);
        out.push('>');
    }
}

/// An existing struct item: the five modeled fields plus everything else, verbatim.
#[derive(Default)]
struct ExistingItem {
    managed: LocationInfo,
    xmlns: Vec<(String, String)>,
    extra_attrs: Vec<(String, String)>,
    extra_children: Vec<String>,
}

impl ExistingItem {
    fn has_extras(&self) -> bool {
        !self.extra_attrs.is_empty() || !self.extra_children.is_empty()
    }

    /// Collect `el`'s fields (attributes and child elements) into this item. The reader matches
    /// location fields by local name inside the struct, so this does too.
    fn absorb(&mut self, el: &Elem, skip_description_child: bool) {
        for attr in &el.attrs {
            if attr.qname == "xmlns" || attr.qname.starts_with("xmlns:") {
                if !self.xmlns.iter().any(|(k, _)| k == &attr.qname) {
                    self.xmlns.push((attr.qname.clone(), attr.value.clone()));
                }
                continue;
            }
            if matches!(attr.qname.as_str(), "rdf:parseType" | "rdf:about" | "xml:lang") {
                continue;
            }
            if !set_managed(&mut self.managed, &attr.local, attr.value.trim()) {
                self.extra_attrs.push((attr.qname.clone(), attr.value.clone()));
            }
        }
        for child in el.child_elems() {
            if skip_description_child && child.is_rdf("Description") {
                continue;
            }
            if let Some(text) = child.simple_text()
                && set_managed(&mut self.managed, &child.local, text.trim())
            {
                continue;
            }
            let mut raw = String::new();
            child.serialize(&mut raw);
            self.extra_children.push(raw);
        }
    }
}

fn set_managed(loc: &mut LocationInfo, local: &str, value: &str) -> bool {
    let target = match local {
        "Sublocation" => &mut loc.sublocation,
        "City" => &mut loc.city,
        "ProvinceState" => &mut loc.state,
        "CountryName" => &mut loc.country,
        "CountryCode" => &mut loc.country_code,
        _ => return false,
    };
    *target = value.to_string();
    true
}

/// The `Iptc4xmpExt:<property>` element of a top-level `rdf:Description`, as a small tree.
fn find_property(existing_xml: &str, property: &str) -> Option<Elem> {
    let mut reader = Reader::from_str(existing_xml);
    reader.config_mut().trim_text(false);
    let mut ns = NsStack::default();
    let mut buf = Vec::new();
    // Depth of open elements below the top-level `rdf:Description` (0 = outside one).
    let mut desc_depth = 0usize;
    // The property subtree being built: open elements, innermost last.
    let mut open: Vec<Elem> = Vec::new();

    loop {
        let event = reader.read_event_into(&mut buf);
        match event {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let is_empty = matches!(event, Ok(Event::Empty(_)));
                ns.push_from_start(e);
                if !open.is_empty() {
                    let el = Elem::from_start(e, &ns);
                    if is_empty {
                        push_child(&mut open, Node::Elem(el));
                    } else {
                        open.push(el);
                    }
                } else if desc_depth == 0 {
                    let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    if super::local_name(&qname) == "Description" && !is_empty {
                        desc_depth = 1;
                    }
                } else {
                    let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                    if desc_depth == 1 && ns.resolve_uri(&qname) == (NS_IPTC_EXT, property) {
                        let el = Elem::from_start(e, &ns);
                        if is_empty {
                            return Some(el);
                        }
                        open.push(el);
                    }
                    if !is_empty {
                        desc_depth += 1;
                    }
                }
                if is_empty {
                    ns.pop();
                }
            }
            Ok(Event::Text(ref e)) if !open.is_empty() => {
                let raw = String::from_utf8_lossy(e.as_ref()).to_string();
                let decoded = e.decode().map(|c| c.into_owned()).unwrap_or_else(|_| raw.clone());
                push_child(&mut open, Node::Text { raw, decoded });
            }
            Ok(Event::GeneralRef(ref e)) if !open.is_empty() => {
                let name = String::from_utf8_lossy(e.as_ref()).to_string();
                let decoded = match e.resolve_char_ref() {
                    Ok(Some(ch)) => ch.to_string(),
                    _ => match name.as_str() {
                        "amp" => "&".into(),
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        other => format!("&{other};"),
                    },
                };
                push_child(
                    &mut open,
                    Node::Text {
                        raw: format!("&{name};"),
                        decoded,
                    },
                );
            }
            Ok(Event::CData(ref e)) if !open.is_empty() => {
                let text = String::from_utf8_lossy(e.as_ref()).to_string();
                push_child(
                    &mut open,
                    Node::Text {
                        raw: format!("<![CDATA[{text}]]>"),
                        decoded: text,
                    },
                );
            }
            Ok(Event::End(_)) => {
                ns.pop();
                if let Some(done) = open.pop() {
                    if open.is_empty() {
                        return Some(done);
                    }
                    push_child(&mut open, Node::Elem(done));
                } else if desc_depth > 0 {
                    desc_depth -= 1;
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }
}

fn push_child(open: &mut [Elem], node: Node) {
    if let Some(parent) = open.last_mut() {
        parent.children.push(node);
    }
}

/// The items of an existing location property: a `rdf:Bag`/`rdf:Seq` of structs, or a single
/// struct (which SwiftUI reads as a one-item list).
fn existing_items(existing_xml: Option<&str>, property: &str) -> Vec<ExistingItem> {
    let Some(prop) = existing_xml.and_then(|x| find_property(x, property)) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    if prop.is_resource() {
        let mut item = ExistingItem::default();
        item.absorb(&prop, false);
        items.push(item);
        return items;
    }
    for child in prop.child_elems() {
        if child.is_rdf("Bag") || child.is_rdf("Seq") || child.is_rdf("Alt") {
            for li in child.child_elems().filter(|e| e.is_rdf("li")) {
                let mut item = ExistingItem::default();
                item.absorb(li, true);
                // `<rdf:li><rdf:Description …>…</rdf:Description></rdf:li>`
                if let Some(desc) = li.child_elems().find(|e| e.is_rdf("Description")) {
                    item.absorb(desc, false);
                }
                items.push(item);
            }
        } else if child.is_rdf("Description") {
            let mut item = ExistingItem::default();
            item.absorb(child, false);
            items.push(item);
        }
    }
    // `<Iptc4xmpExt:LocationCreated Iptc4xmpExt:City="…"/>`
    if items.is_empty() && prop.attrs.iter().any(|a| !a.qname.starts_with("xmlns")) {
        let mut item = ExistingItem::default();
        item.absorb(&prop, false);
        items.push(item);
    }
    items
}

/// Write `Iptc4xmpExt:<property>` from `locations` (already filtered to non-empty entries),
/// keeping each existing item's unmodeled fields. Writes nothing when no item remains.
pub(super) fn write_location_list(
    xml: &mut String,
    property: &str,
    locations: &[&LocationInfo],
    existing_xml: Option<&str>,
) {
    let mut model = locations.iter().copied().filter(|l| !l.is_empty());
    let mut items: Vec<(LocationInfo, Option<ExistingItem>)> = Vec::new();
    for existing in existing_items(existing_xml, property) {
        if existing.managed.is_empty() {
            // Nothing this app models: the reader never saw it, so keep it as it is.
            if existing.has_extras() {
                items.push((LocationInfo::default(), Some(existing)));
            }
            continue;
        }
        if let Some(loc) = model.next() {
            items.push((loc.clone(), Some(existing)));
        }
    }
    items.extend(model.map(|loc| (loc.clone(), None)));
    if items.is_empty() {
        return;
    }

    xml.push_str(&format!("   <Iptc4xmpExt:{property}>\n    <rdf:Bag>\n"));
    for (loc, existing) in &items {
        xml.push_str("     <rdf:li rdf:parseType=\"Resource\"");
        if let Some(existing) = existing {
            for (k, v) in &existing.xmlns {
                xml.push_str(&format!("\n     {k}=\"{}\"", escape_xml(v)));
            }
        }
        push_attr(xml, "Iptc4xmpExt:Sublocation", &loc.sublocation);
        push_attr(xml, "Iptc4xmpExt:City", &loc.city);
        push_attr(xml, "Iptc4xmpExt:ProvinceState", &loc.state);
        push_attr(xml, "Iptc4xmpExt:CountryName", &loc.country);
        push_attr(xml, "Iptc4xmpExt:CountryCode", &loc.country_code);
        let Some(existing) = existing else {
            xml.push_str("/>\n");
            continue;
        };
        for (k, v) in &existing.extra_attrs {
            xml.push_str(&format!("\n     {k}=\"{}\"", escape_xml(v)));
        }
        if existing.extra_children.is_empty() {
            xml.push_str("/>\n");
            continue;
        }
        xml.push_str(">\n");
        for child in &existing.extra_children {
            xml.push_str("      ");
            xml.push_str(child);
            xml.push('\n');
        }
        xml.push_str("     </rdf:li>\n");
    }
    xml.push_str(&format!("    </rdf:Bag>\n   </Iptc4xmpExt:{property}>\n"));
}

#[cfg(test)]
mod tests {
    use super::super::{parse_xmp, serialize_xmp_preserving};
    use crate::metadata::model::{LocationInfo, PhotoMetadata};

    fn packet(body_attrs: &str, children: &str) -> String {
        format!(
            r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    xmlns:Iptc4xmpCore="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/"
    xmlns:Iptc4xmpExt="http://iptc.org/std/Iptc4xmpExt/2008-02-29/"
    xmlns:exif="http://ns.adobe.com/exif/1.0/"
    xmlns:xmpG="http://example.com/thirdparty/"
    {body_attrs}>
{children}
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#
        )
    }

    fn oslo() -> LocationInfo {
        LocationInfo {
            city: "Oslo".into(),
            country: "Norway".into(),
            ..Default::default()
        }
    }

    const STRUCTURED: &str = r#"   <Iptc4xmpExt:LocationCreated>
    <rdf:Bag>
     <rdf:li rdf:parseType="Resource">
      <Iptc4xmpExt:City>Oslo</Iptc4xmpExt:City>
      <Iptc4xmpExt:CountryName>Norway</Iptc4xmpExt:CountryName>
      <Iptc4xmpExt:WorldRegion>Europe</Iptc4xmpExt:WorldRegion>
      <Iptc4xmpExt:LocationName>
       <rdf:Alt><rdf:li xml:lang="x-default">Oslo S &amp; Jernbanetorget</rdf:li></rdf:Alt>
      </Iptc4xmpExt:LocationName>
      <Iptc4xmpExt:LocationId>
       <rdf:Bag><rdf:li>http://sws.geonames.org/3143244/</rdf:li></rdf:Bag>
      </Iptc4xmpExt:LocationId>
      <exif:GPSLatitude>59,54.8340N</exif:GPSLatitude>
      <exif:GPSLongitude>10,45.1320E</exif:GPSLongitude>
     </rdf:li>
    </rdf:Bag>
   </Iptc4xmpExt:LocationCreated>"#;

    #[test]
    fn legacy_location_fields_never_become_a_structured_location() {
        let xml = packet(
            r#"photoshop:City="Bergen" photoshop:Country="Norway" Iptc4xmpCore:CountryCode="NOR""#,
            "",
        );
        let parsed = parse_xmp(&xml).metadata;
        assert_eq!(parsed.location_created.city, "Bergen");
        assert!(parsed.locations_created.is_empty());

        let out = serialize_xmp_preserving(Some(&xml), &parsed, None);
        assert!(!out.contains("LocationCreated"), "{out}");
        assert!(out.contains(r#"photoshop:City="Bergen""#));
        let reread = parse_xmp(&out).metadata;
        assert_eq!(reread.location_created, parsed.location_created);
        assert!(reread.locations_created.is_empty());
    }

    #[test]
    fn structured_location_created_reads_into_its_own_list() {
        let xml = packet("", STRUCTURED);
        let parsed = parse_xmp(&xml).metadata;
        assert_eq!(parsed.locations_created, vec![oslo()]);
        assert!(parsed.location_created.is_empty(), "no legacy fallback");
        // GPS inside the struct belongs to the location, not to the photo.
        assert_eq!(parsed.gps_latitude, None);
        assert_eq!(parsed.gps_longitude, None);
        assert!(parsed.has_descriptive_content());
    }

    #[test]
    fn structured_location_round_trip_keeps_unmodeled_fields() {
        let xml = packet("", STRUCTURED);
        let parsed = parse_xmp(&xml).metadata;
        let out = serialize_xmp_preserving(Some(&xml), &parsed, None);
        assert!(!out.contains("photoshop:City"), "no legacy copy: {out}");
        assert!(out.contains("<Iptc4xmpExt:WorldRegion>Europe</Iptc4xmpExt:WorldRegion>"));
        assert!(out.contains("Oslo S &amp; Jernbanetorget"));
        assert!(out.contains("http://sws.geonames.org/3143244/"));
        assert!(out.contains("<exif:GPSLatitude>59,54.8340N</exif:GPSLatitude>"));
        let reread = parse_xmp(&out).metadata;
        assert_eq!(reread.locations_created, vec![oslo()]);
        assert_eq!(reread.gps_latitude, None);
        // Stable on a second save.
        assert_eq!(serialize_xmp_preserving(Some(&out), &reread, None), out);
    }

    #[test]
    fn editing_a_structured_location_keeps_its_identifiers() {
        let xml = packet("", STRUCTURED);
        let mut meta = parse_xmp(&xml).metadata;
        meta.locations_created[0].sublocation = "Jernbanetorget".into();
        meta.locations_created.push(LocationInfo {
            city: "Bergen".into(),
            ..Default::default()
        });
        let out = serialize_xmp_preserving(Some(&xml), &meta, None);
        let reread = parse_xmp(&out).metadata;
        assert_eq!(reread.locations_created, meta.locations_created);
        assert_eq!(out.matches("http://sws.geonames.org/3143244/").count(), 1);
        assert!(out.contains("Iptc4xmpExt:Sublocation=\"Jernbanetorget\""));
    }

    #[test]
    fn clearing_structured_locations_removes_the_property() {
        let xml = packet("", STRUCTURED);
        let mut meta = parse_xmp(&xml).metadata;
        meta.locations_created.clear();
        let out = serialize_xmp_preserving(Some(&xml), &meta, None);
        assert!(!out.contains("LocationCreated"), "{out}");
    }

    #[test]
    fn items_without_modeled_fields_survive_untouched() {
        let xml = packet(
            "",
            r#"   <Iptc4xmpExt:LocationCreated>
    <rdf:Bag>
     <rdf:li rdf:parseType="Resource" Iptc4xmpExt:WorldRegion="Europe" xmpG:Note="kept"/>
     <rdf:li rdf:parseType="Resource" Iptc4xmpExt:City="Oslo" Iptc4xmpExt:CountryName="Norway"/>
    </rdf:Bag>
   </Iptc4xmpExt:LocationCreated>"#,
        );
        let mut meta = parse_xmp(&xml).metadata;
        assert_eq!(meta.locations_created, vec![oslo()]);
        meta.locations_created.clear();
        let out = serialize_xmp_preserving(Some(&xml), &meta, None);
        assert!(out.contains(r#"Iptc4xmpExt:WorldRegion="Europe""#), "{out}");
        assert!(out.contains(r#"xmpG:Note="kept""#), "{out}");
        assert!(!out.contains("Oslo"), "{out}");
    }

    #[test]
    fn a_single_struct_without_a_bag_is_one_location() {
        for body in [
            r#"   <Iptc4xmpExt:LocationCreated rdf:parseType="Resource">
    <Iptc4xmpExt:City>Oslo</Iptc4xmpExt:City>
    <Iptc4xmpExt:CountryName>Norway</Iptc4xmpExt:CountryName>
   </Iptc4xmpExt:LocationCreated>"#,
            r#"   <Iptc4xmpExt:LocationCreated>
    <rdf:Description Iptc4xmpExt:City="Oslo" Iptc4xmpExt:CountryName="Norway"/>
   </Iptc4xmpExt:LocationCreated>"#,
        ] {
            let xml = packet("", body);
            let meta = parse_xmp(&xml).metadata;
            assert_eq!(meta.locations_created, vec![oslo()], "{body}");
            let out = serialize_xmp_preserving(Some(&xml), &meta, None);
            assert_eq!(parse_xmp(&out).metadata.locations_created, vec![oslo()]);
        }
    }

    #[test]
    fn location_shown_keeps_unmodeled_fields_and_its_gps_stays_inside() {
        let xml = packet(
            "",
            &STRUCTURED.replace("LocationCreated", "LocationShown"),
        );
        let meta = parse_xmp(&xml).metadata;
        assert_eq!(meta.location_shown, oslo());
        assert!(meta.locations_created.is_empty());
        assert_eq!(meta.gps_latitude, None);
        let out = serialize_xmp_preserving(Some(&xml), &meta, None);
        assert!(out.contains("<Iptc4xmpExt:WorldRegion>Europe</Iptc4xmpExt:WorldRegion>"));
        assert_eq!(parse_xmp(&out).metadata.location_shown, oslo());
    }

    #[test]
    fn a_new_structured_location_is_written_from_the_model() {
        let meta = PhotoMetadata {
            locations_created: vec![LocationInfo::default(), oslo()],
            ..Default::default()
        };
        let out = serialize_xmp_preserving(None, &meta, None);
        assert_eq!(out.matches("<rdf:li rdf:parseType=\"Resource\"").count(), 1);
        assert_eq!(parse_xmp(&out).metadata.locations_created, vec![oslo()]);
        assert!(!out.contains("photoshop:City"));
    }

    #[test]
    fn merge_replaces_structured_locations_only_with_a_non_empty_list() {
        let mut base = PhotoMetadata {
            locations_created: vec![oslo()],
            ..Default::default()
        };
        base.merge_from(&PhotoMetadata {
            locations_created: vec![LocationInfo::default()],
            ..Default::default()
        });
        assert_eq!(base.locations_created, vec![oslo()]);
        let bergen = LocationInfo {
            city: "Bergen".into(),
            ..Default::default()
        };
        base.merge_from(&PhotoMetadata {
            locations_created: vec![bergen.clone()],
            ..Default::default()
        });
        assert_eq!(base.locations_created, vec![bergen]);
    }
}
