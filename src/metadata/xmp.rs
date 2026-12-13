use crate::edits::{EditSettings, RedactRegion};
use crate::metadata::model::{ColorLabel, DigitalSourceType, PhotoMetadata};
use quick_xml::Reader;
use quick_xml::events::Event;

/// Standard Adobe XMP APP1 header for JPEG segments.
pub const XMP_APP1_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// Result of parsing an XMP packet (both IPTC/XMP metadata and optional `apa:` edits).
#[derive(Debug, Clone, Default)]
pub struct ParsedXmp {
    pub metadata: PhotoMetadata,
    pub edits: Option<EditSettings>,
}

/// Parse an XMP XML string (with or without `<?xpacket ...?>` wrapper) into `ParsedXmp`.
pub fn parse_xmp(xml: &str) -> ParsedXmp {
    let mut result = ParsedXmp::default();
    let mut edits = EditSettings::default();
    let mut has_apa_edits = false;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<String> = Vec::new();
    let mut in_location_shown = false;
    let mut in_contact_info = false;
    let mut text_buf = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = local_name(&name).to_string();
                if local == "LocationShown" {
                    in_location_shown = true;
                } else if local == "CreatorContactInfo" {
                    in_contact_info = true;
                }
                parse_element_attributes(
                    &e,
                    &mut result.metadata,
                    &mut edits,
                    &mut has_apa_edits,
                    in_location_shown,
                    in_contact_info,
                );
                stack.push(name);
                text_buf.clear();
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = local_name(&name);
                let loc_shown = in_location_shown || local == "LocationShown";
                let contact = in_contact_info || local == "CreatorContactInfo";
                parse_element_attributes(
                    &e,
                    &mut result.metadata,
                    &mut edits,
                    &mut has_apa_edits,
                    loc_shown,
                    contact,
                );
            }
            Ok(Event::Text(e)) => {
                if let Ok(decoded) = e.decode() {
                    text_buf.push_str(&decoded);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Ok(Some(ch)) = e.resolve_char_ref() {
                    text_buf.push(ch);
                } else if let Ok(name) = e.decode() {
                    match name.as_ref() {
                        "amp" => text_buf.push('&'),
                        "lt" => text_buf.push('<'),
                        "gt" => text_buf.push('>'),
                        "quot" => text_buf.push('"'),
                        "apos" => text_buf.push('\''),
                        other => {
                            text_buf.push('&');
                            text_buf.push_str(other);
                            text_buf.push(';');
                        }
                    }
                }
            }
            Ok(Event::CData(e)) => {
                text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let local = local_name(&name).to_string();
                let text = text_buf.trim().to_string();

                if !text.is_empty() {
                    if local == "li" {
                        // Look up the container property above rdf:Bag / rdf:Seq / rdf:Alt
                        let prop = parent_property(&stack);
                        apply_list_item(prop.as_deref(), &text, &mut result.metadata);
                    } else {
                        apply_scalar_property(
                            &name,
                            &text,
                            &mut result.metadata,
                            &mut edits,
                            &mut has_apa_edits,
                            in_location_shown,
                            in_contact_info,
                        );
                    }
                }

                stack.pop();
                if local == "LocationShown" {
                    in_location_shown = false;
                } else if local == "CreatorContactInfo" {
                    in_contact_info = false;
                }
                text_buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    if has_apa_edits {
        result.edits = Some(edits);
    }

    result
}

fn parse_element_attributes(
    e: &quick_xml::events::BytesStart<'_>,
    meta: &mut PhotoMetadata,
    edits: &mut EditSettings,
    has_apa_edits: &mut bool,
    in_location_shown: bool,
    in_contact_info: bool,
) {
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
        if key.starts_with("xmlns") || key == "rdf:about" || key == "xml:lang" {
            continue;
        }
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).to_string());
        let trimmed = val.trim();
        if trimmed.is_empty() {
            continue;
        }
        apply_scalar_property(
            &key,
            trimmed,
            meta,
            edits,
            has_apa_edits,
            in_location_shown,
            in_contact_info,
        );
    }
}

fn parent_property(stack: &[String]) -> Option<String> {
    // Walk upwards skipping `rdf:li`, `rdf:Bag`, `rdf:Seq`, `rdf:Alt`
    for tag in stack.iter().rev() {
        let loc = local_name(tag);
        if !matches!(loc, "li" | "Bag" | "Seq" | "Alt" | "Description") {
            return Some(tag.clone());
        }
    }
    None
}

fn local_name(qname: &str) -> &str {
    qname.rsplit(':').next().unwrap_or(qname)
}

fn apply_list_item(prop: Option<&str>, text: &str, meta: &mut PhotoMetadata) {
    let Some(prop) = prop else {
        return;
    };
    let loc = local_name(prop);
    match loc {
        "subject" => {
            meta.add_keyword(text);
            meta.has_saved_metadata = true;
        }
        "creator" => {
            if !meta.creators.iter().any(|c| c == text) {
                meta.creators.push(text.to_string());
            }
            meta.has_saved_metadata = true;
        }
        "description" => {
            if meta.description.is_empty() {
                meta.description = text.to_string();
            }
            meta.has_saved_metadata = true;
        }
        "title" => {
            if meta.title.is_empty() {
                meta.title = text.to_string();
            }
            meta.has_saved_metadata = true;
        }
        "rights" => {
            if meta.copyright.is_empty() {
                meta.copyright = text.to_string();
            }
            meta.has_saved_metadata = true;
        }
        "UsageTerms" => {
            if meta.rights_usage_terms.is_empty() {
                meta.rights_usage_terms = text.to_string();
            }
            meta.has_saved_metadata = true;
        }
        "PersonInImage" => {
            meta.add_person(text);
            meta.has_saved_metadata = true;
        }
        _ => {}
    }
}

fn apply_scalar_property(
    qname: &str,
    value: &str,
    meta: &mut PhotoMetadata,
    edits: &mut EditSettings,
    has_apa_edits: &mut bool,
    in_location_shown: bool,
    in_contact_info: bool,
) {
    let loc = local_name(qname);
    let prefix = qname.split(':').next().unwrap_or("");

    // Custom Aagedal Photo Agent non-destructive edit namespace (`apa:`)
    if prefix == "apa" {
        if loc == "RotationQuarterTurns" {
            if let Ok(rot) = value.parse::<u8>() {
                edits.rotation_quarter_turns = rot % 4;
                *has_apa_edits = true;
            }
            return;
        }
        if loc == "Redactions" {
            let parsed = RedactRegion::parse_list(value);
            if !parsed.is_empty() {
                edits.redactions = parsed;
                *has_apa_edits = true;
            }
            return;
        }
        if loc == "LayersJson" {
            if let Ok(parsed) = serde_json::from_str::<Vec<crate::edits::MaskLayer>>(value)
                && !parsed.is_empty()
            {
                edits.layers = parsed;
                *has_apa_edits = true;
            }
            return;
        }
        if let Ok(v) = value.parse::<f32>() {
            match loc {
                "Exposure" => {
                    edits.exposure = v;
                    *has_apa_edits = true;
                }
                "Contrast" => {
                    edits.contrast = v;
                    *has_apa_edits = true;
                }
                "Highlights" => {
                    edits.highlights = v;
                    *has_apa_edits = true;
                }
                "Shadows" => {
                    edits.shadows = v;
                    *has_apa_edits = true;
                }
                "Whites" => {
                    edits.whites = v;
                    *has_apa_edits = true;
                }
                "Blacks" => {
                    edits.blacks = v;
                    *has_apa_edits = true;
                }
                "Temperature" => {
                    edits.temperature = v;
                    *has_apa_edits = true;
                }
                "Tint" => {
                    edits.tint = v;
                    *has_apa_edits = true;
                }
                "Saturation" => {
                    edits.saturation = v;
                    *has_apa_edits = true;
                }
                "Vibrance" => {
                    edits.vibrance = v;
                    *has_apa_edits = true;
                }
                "Density" => {
                    edits.density = v;
                    *has_apa_edits = true;
                }
                "Sharpness" => {
                    edits.sharpness = v;
                    *has_apa_edits = true;
                }
                "Clarity" => {
                    edits.clarity = v;
                    *has_apa_edits = true;
                }
                "Dehaze" => {
                    edits.dehaze = v;
                    *has_apa_edits = true;
                }
                "CurveBlacks" => {
                    edits.tone_curve[0] = v;
                    *has_apa_edits = true;
                }
                "CurveShadows" => {
                    edits.tone_curve[1] = v;
                    *has_apa_edits = true;
                }
                "CurveMidtones" => {
                    edits.tone_curve[2] = v;
                    *has_apa_edits = true;
                }
                "CurveHighlights" => {
                    edits.tone_curve[3] = v;
                    *has_apa_edits = true;
                }
                "CurveWhites" => {
                    edits.tone_curve[4] = v;
                    *has_apa_edits = true;
                }
                "CropX" => {
                    edits.crop.x = v;
                    *has_apa_edits = true;
                }
                "CropY" => {
                    edits.crop.y = v;
                    *has_apa_edits = true;
                }
                "CropW" => {
                    edits.crop.w = v;
                    *has_apa_edits = true;
                }
                "CropH" => {
                    edits.crop.h = v;
                    *has_apa_edits = true;
                }
                _ => {}
            }
        }
        return;
    }

    if in_contact_info || loc.starts_with("Ci") {
        match loc {
            "CiAdrExtadr" => {
                meta.contact.address = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CiAdrCity" => {
                meta.contact.city = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CiAdrRegion" => {
                meta.contact.region = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CiAdrPcode" => {
                meta.contact.postal_code = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CiAdrCtry" => {
                meta.contact.country = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CiEmailWork" => {
                meta.contact.email = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CiTelWork" => {
                meta.contact.phone = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CiUrlWork" => {
                meta.contact.website = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            _ => {}
        }
    }

    if in_location_shown {
        match loc {
            "Sublocation" => {
                meta.location_shown.sublocation = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "City" => {
                meta.location_shown.city = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "ProvinceState" => {
                meta.location_shown.state = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CountryName" => {
                meta.location_shown.country = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            "CountryCode" => {
                meta.location_shown.country_code = value.to_string();
                meta.has_saved_metadata = true;
                return;
            }
            _ => {}
        }
    }

    match loc {
        "Headline" => {
            meta.headline = value.to_string();
            meta.has_saved_metadata = true;
        }
        "description" => {
            meta.description = value.to_string();
            meta.has_saved_metadata = true;
        }
        "title" => {
            meta.title = value.to_string();
            meta.has_saved_metadata = true;
        }
        "rights" => {
            meta.copyright = value.to_string();
            meta.has_saved_metadata = true;
        }
        "UsageTerms" => {
            meta.rights_usage_terms = value.to_string();
            meta.has_saved_metadata = true;
        }
        "Credit" => {
            meta.credit = value.to_string();
            meta.has_saved_metadata = true;
        }
        "Source" => {
            meta.source = value.to_string();
            meta.has_saved_metadata = true;
        }
        "City" => {
            meta.location_created.city = value.to_string();
            meta.has_saved_metadata = true;
        }
        "State" => {
            meta.location_created.state = value.to_string();
            meta.has_saved_metadata = true;
        }
        "Country" => {
            meta.location_created.country = value.to_string();
            meta.has_saved_metadata = true;
        }
        "Location" => {
            meta.location_created.sublocation = value.to_string();
            meta.has_saved_metadata = true;
        }
        "CountryCode" => {
            meta.location_created.country_code = value.to_string();
            meta.has_saved_metadata = true;
        }
        "DateCreated" => {
            meta.date_created = Some(value.to_string());
        }
        "DigitalSourceType" => {
            meta.digital_source_type = DigitalSourceType::from_uri_or_label(value);
            if meta.digital_source_type != DigitalSourceType::None {
                meta.has_saved_metadata = true;
            }
        }
        "Rating" => {
            if let Ok(r) = value.parse::<i32>() {
                meta.rating = r.clamp(0, 5) as u8;
                meta.has_saved_metadata = true;
            }
        }
        "Label" => {
            meta.color_label = ColorLabel::from_xmp(value);
            if meta.color_label != ColorLabel::None {
                meta.has_saved_metadata = true;
            }
        }
        "GPSLatitude" => {
            meta.gps_latitude = parse_xmp_gps(value);
        }
        "GPSLongitude" => {
            meta.gps_longitude = parse_xmp_gps(value);
        }
        _ => {}
    }
}

/// Serialize `PhotoMetadata` + optional non-destructive `EditSettings` into a standards-compliant
/// Adobe/IPTC/Photo Mechanic compatible XMP packet (UTF-8).
pub fn serialize_xmp(meta: &PhotoMetadata, edits: Option<&EditSettings>) -> String {
    let mut xml = String::with_capacity(2048);
    xml.push_str("<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    xml.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Aagedal Photo Agent Rust\">\n");
    xml.push_str(" <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    xml.push_str(
        "  <rdf:Description rdf:about=\"\"\n\
         \x20   xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\
         \x20   xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"\n\
         \x20   xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n\
         \x20   xmlns:xmpRights=\"http://ns.adobe.com/xap/1.0/rights/\"\n\
         \x20   xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\"\n\
         \x20   xmlns:Iptc4xmpExt=\"http://iptc.org/std/Iptc4xmpExt/2008-02-29/\"\n\
         \x20   xmlns:exif=\"http://ns.adobe.com/exif/1.0/\"\n\
         \x20   xmlns:apa=\"https://aagedal.me/ns/photo-agent/1.0/\"",
    );

    if meta.rating > 0 {
        xml.push_str(&format!("\n    xmp:Rating=\"{}\"", meta.rating.min(5)));
    }
    if let Some(lbl) = meta.color_label.xmp_value() {
        xml.push_str(&format!("\n    xmp:Label=\"{}\"", escape_xml(lbl)));
    }
    if !meta.headline.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Headline=\"{}\"",
            escape_xml(meta.headline.trim())
        ));
    }
    if !meta.credit.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Credit=\"{}\"",
            escape_xml(meta.credit.trim())
        ));
    }
    if !meta.source.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Source=\"{}\"",
            escape_xml(meta.source.trim())
        ));
    }
    if let Some(dt) = &meta.date_created
        && !dt.trim().is_empty()
    {
        xml.push_str(&format!(
            "\n    photoshop:DateCreated=\"{}\"",
            escape_xml(dt.trim())
        ));
    }
    if !meta.location_created.city.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:City=\"{}\"",
            escape_xml(meta.location_created.city.trim())
        ));
    }
    if !meta.location_created.state.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:State=\"{}\"",
            escape_xml(meta.location_created.state.trim())
        ));
    }
    if !meta.location_created.country.trim().is_empty() {
        xml.push_str(&format!(
            "\n    photoshop:Country=\"{}\"",
            escape_xml(meta.location_created.country.trim())
        ));
    }
    if !meta.location_created.sublocation.trim().is_empty() {
        xml.push_str(&format!(
            "\n    Iptc4xmpCore:Location=\"{}\"",
            escape_xml(meta.location_created.sublocation.trim())
        ));
    }
    if !meta.location_created.country_code.trim().is_empty() {
        xml.push_str(&format!(
            "\n    Iptc4xmpCore:CountryCode=\"{}\"",
            escape_xml(meta.location_created.country_code.trim())
        ));
    }
    if let Some(uri) = meta.digital_source_type.uri() {
        xml.push_str(&format!(
            "\n    Iptc4xmpExt:DigitalSourceType=\"{}\"",
            escape_xml(uri)
        ));
    }
    if let (Some(lat), Some(lon)) = (meta.gps_latitude, meta.gps_longitude) {
        xml.push_str(&format!(
            "\n    exif:GPSLatitude=\"{}\"\n    exif:GPSLongitude=\"{}\"",
            format_xmp_gps(lat, 'N', 'S'),
            format_xmp_gps(lon, 'E', 'W')
        ));
    }

    if let Some(e) = edits
        && !e.is_identity()
    {
        xml.push_str(&format!(
            "\n    apa:Exposure=\"{:.3}\"\n    apa:Contrast=\"{:.2}\"\n    apa:Highlights=\"{:.2}\"\n    apa:Shadows=\"{:.2}\"\n    apa:Whites=\"{:.2}\"\n    apa:Blacks=\"{:.2}\"\n    apa:Temperature=\"{:.2}\"\n    apa:Tint=\"{:.2}\"\n    apa:Saturation=\"{:.2}\"\n    apa:Vibrance=\"{:.2}\"\n    apa:Density=\"{:.2}\"\n    apa:Sharpness=\"{:.2}\"\n    apa:Clarity=\"{:.2}\"\n    apa:Dehaze=\"{:.2}\"\n    apa:CurveBlacks=\"{:.3}\"\n    apa:CurveShadows=\"{:.3}\"\n    apa:CurveMidtones=\"{:.3}\"\n    apa:CurveHighlights=\"{:.3}\"\n    apa:CurveWhites=\"{:.3}\"\n    apa:RotationQuarterTurns=\"{}\"",
            e.exposure,
            e.contrast,
            e.highlights,
            e.shadows,
            e.whites,
            e.blacks,
            e.temperature,
            e.tint,
            e.saturation,
            e.vibrance,
            e.density,
            e.sharpness,
            e.clarity,
            e.dehaze,
            e.tone_curve[0],
            e.tone_curve[1],
            e.tone_curve[2],
            e.tone_curve[3],
            e.tone_curve[4],
            e.rotation_quarter_turns,
        ));
        if !e.crop.is_full() {
            let c = e.crop.sanitized();
            xml.push_str(&format!(
                "\n    apa:CropX=\"{:.4}\"\n    apa:CropY=\"{:.4}\"\n    apa:CropW=\"{:.4}\"\n    apa:CropH=\"{:.4}\"",
                c.x, c.y, c.w, c.h
            ));
        }
        if !e.redactions.is_empty() {
            let encoded = RedactRegion::serialize_list(&e.redactions);
            xml.push_str(&format!("\n    apa:Redactions=\"{}\"", escape_xml(&encoded)));
        }
        if !e.layers.is_empty()
            && let Ok(json) = serde_json::to_string(&e.layers)
        {
            xml.push_str(&format!("\n    apa:LayersJson=\"{}\"", escape_xml(&json)));
        }
    }

    xml.push_str(">\n");

    if !meta.title.trim().is_empty() {
        write_alt(&mut xml, "dc:title", meta.title.trim());
    }
    if !meta.description.trim().is_empty() {
        write_alt(&mut xml, "dc:description", meta.description.trim());
    }
    if !meta.copyright.trim().is_empty() {
        write_alt(&mut xml, "dc:rights", meta.copyright.trim());
    }
    if !meta.rights_usage_terms.trim().is_empty() {
        write_alt(
            &mut xml,
            "xmpRights:UsageTerms",
            meta.rights_usage_terms.trim(),
        );
    }
    if !meta.creators.is_empty() {
        write_seq(&mut xml, "dc:creator", &meta.creators);
    }
    if !meta.keywords.is_empty() {
        write_bag(&mut xml, "dc:subject", &meta.keywords);
    }
    if !meta.person_shown.is_empty() {
        write_bag(&mut xml, "Iptc4xmpExt:PersonInImage", &meta.person_shown);
    }
    if !meta.contact.is_empty() {
        xml.push_str("   <Iptc4xmpCore:CreatorContactInfo rdf:parseType=\"Resource\"");
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrExtadr", &meta.contact.address);
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrCity", &meta.contact.city);
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrRegion", &meta.contact.region);
        push_attr(
            &mut xml,
            "Iptc4xmpCore:CiAdrPcode",
            &meta.contact.postal_code,
        );
        push_attr(&mut xml, "Iptc4xmpCore:CiAdrCtry", &meta.contact.country);
        push_attr(&mut xml, "Iptc4xmpCore:CiEmailWork", &meta.contact.email);
        push_attr(&mut xml, "Iptc4xmpCore:CiTelWork", &meta.contact.phone);
        push_attr(&mut xml, "Iptc4xmpCore:CiUrlWork", &meta.contact.website);
        xml.push_str("/>\n");
    }
    if !meta.location_shown.is_empty() {
        xml.push_str("   <Iptc4xmpExt:LocationShown>\n    <rdf:Bag>\n     <rdf:li rdf:parseType=\"Resource\"");
        push_attr(
            &mut xml,
            "Iptc4xmpExt:Sublocation",
            &meta.location_shown.sublocation,
        );
        push_attr(&mut xml, "Iptc4xmpExt:City", &meta.location_shown.city);
        push_attr(
            &mut xml,
            "Iptc4xmpExt:ProvinceState",
            &meta.location_shown.state,
        );
        push_attr(
            &mut xml,
            "Iptc4xmpExt:CountryName",
            &meta.location_shown.country,
        );
        push_attr(
            &mut xml,
            "Iptc4xmpExt:CountryCode",
            &meta.location_shown.country_code,
        );
        xml.push_str("/>\n    </rdf:Bag>\n   </Iptc4xmpExt:LocationShown>\n");
    }

    xml.push_str("  </rdf:Description>\n");
    xml.push_str(" </rdf:RDF>\n");
    xml.push_str("</x:xmpmeta>\n");
    xml.push_str("<?xpacket end=\"w\"?>\n");
    xml
}

fn push_attr(xml: &mut String, name: &str, value: &str) {
    let v = value.trim();
    if !v.is_empty() {
        xml.push_str(&format!("\n     {name}=\"{}\"", escape_xml(v)));
    }
}

fn write_alt(xml: &mut String, tag: &str, value: &str) {
    xml.push_str(&format!(
        "   <{tag}>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n    </rdf:Alt>\n   </{tag}>\n",
        escape_xml(value)
    ));
}

fn write_seq(xml: &mut String, tag: &str, items: &[String]) {
    xml.push_str(&format!("   <{tag}>\n    <rdf:Seq>\n"));
    for item in items {
        if !item.trim().is_empty() {
            xml.push_str(&format!("     <rdf:li>{}</rdf:li>\n", escape_xml(item.trim())));
        }
    }
    xml.push_str(&format!("    </rdf:Seq>\n   </{tag}>\n"));
}

fn write_bag(xml: &mut String, tag: &str, items: &[String]) {
    xml.push_str(&format!("   <{tag}>\n    <rdf:Bag>\n"));
    for item in items {
        if !item.trim().is_empty() {
            xml.push_str(&format!("     <rdf:li>{}</rdf:li>\n", escape_xml(item.trim())));
        }
    }
    xml.push_str(&format!("    </rdf:Bag>\n   </{tag}>\n"));
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn format_xmp_gps(coord: f64, pos_hemi: char, neg_hemi: char) -> String {
    let hemi = if coord < 0.0 { neg_hemi } else { pos_hemi };
    let abs = coord.abs();
    let deg = abs.floor() as u32;
    let mins = (abs - deg as f64) * 60.0;
    format!("{deg},{mins:.6}{hemi}")
}

fn parse_xmp_gps(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Decimal degrees fallback
    if let Ok(d) = trimmed.parse::<f64>() {
        return Some(d);
    }
    let last = trimmed.chars().last()?;
    let sign = match last {
        'S' | 's' | 'W' | 'w' => -1.0,
        'N' | 'n' | 'E' | 'e' => 1.0,
        _ => return None,
    };
    let body = &trimmed[..trimmed.len() - 1];
    let parts: Vec<&str> = body.split(',').collect();
    if parts.len() == 2 {
        let deg: f64 = parts[0].trim().parse().ok()?;
        let mins: f64 = parts[1].trim().parse().ok()?;
        Some(sign * (deg + mins / 60.0))
    } else if parts.len() == 3 {
        let deg: f64 = parts[0].trim().parse().ok()?;
        let mins: f64 = parts[1].trim().parse().ok()?;
        let secs: f64 = parts[2].trim().parse().ok()?;
        Some(sign * (deg + mins / 60.0 + secs / 3600.0))
    } else {
        None
    }
}
