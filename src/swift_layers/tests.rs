//! Synthetic SwiftUI packets (hand-written, mirroring SwiftExif's output shape: `ns1:` for the
//! aaphoto namespace, struct fields as attributes of a nested `rdf:Description`).

use super::*;
use crate::edits::{BrushDab, EditSettings, LayerRef, MaskKind, MaskLayer};
use crate::metadata::develop_xmp::{attach_read_context, edits_for_carrier};
use crate::metadata::model::{PhotoMetadata, TechnicalMeta};
use crate::metadata::xmp::{parse_xmp, serialize_xmp_preserving};
use std::path::Path;

const ELLIPSE_ID: &str = "0A1B2C3D4E5F40718293A4B5C6D7E8F9";
const GRADIENT_ID: &str = "1A1B2C3D4E5F40718293A4B5C6D7E8F9";
const BRUSH_ID: &str = "2A1B2C3D4E5F40718293A4B5C6D7E8F9";
const AI_ID: &str = "3A1B2C3D4E5F40718293A4B5C6D7E8F9";
const LUT_ID: &str = "4A1B2C3D4E5F40718293A4B5C6D7E8F9";
const CST_ID: &str = "5A1B2C3D4E5F40718293A4B5C6D7E8F9";
const WM_ID: &str = "6F1C2E7A-0000-4000-8000-000000000001";
const WM_ASSET: &str = "6F1C2E7A-0000-4000-8000-0000000000AA";

fn dashed(id: &str) -> String {
    uuid::Uuid::parse_str(id).unwrap().to_string().to_uppercase()
}

/// A 32×16 matte: the left half white.
fn ai_png_b64() -> String {
    let mut img = image::GrayImage::new(32, 16);
    for y in 0..16 {
        for x in 0..16 {
            img.put_pixel(x, y, image::Luma([255]));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

const CUBE: &str = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";

fn correction(id: &str, name: &str, extra: &str, mask: &str) -> String {
    format!(
        r#"    <rdf:li>
     <rdf:Description
      crs:CorrectionActive="true"
      crs:CorrectionAmount="1"
      crs:CorrectionName="{name}"
      crs:CorrectionSyncID="{id}"
      crs:What="Correction"
      crs:LocalExposure2012="0.25"
      crs:LocalContrast2012="0.1"{extra}>
      <crs:CorrectionMasks>
       <rdf:Seq>
{mask}
       </rdf:Seq>
      </crs:CorrectionMasks>
     </rdf:Description>
    </rdf:li>
"#
    )
}

fn swift_packet() -> String {
    let ellipse = correction(
        ELLIPSE_ID,
        "Face light",
        "\n      ns1:AnonymizerSeed=\"99\"\n      ns1:AnonymizerBlur=\"True\"\n      ns1:AnonymizerBlurRadius=\"30.0\"",
        r#"        <rdf:li>
         <rdf:Description crs:What="Mask/CircularGradient" crs:Top="0.2" crs:Left="0.3" crs:Bottom="0.6" crs:Right="0.5" crs:Angle="20" crs:Feather="40" crs:Midpoint="50" crs:Roundness="0" crs:Flipped="true" crs:MaskActive="true" crs:MaskBlendMode="0" crs:MaskInverted="false" crs:MaskName="Radial Gradient 1" crs:MaskSyncID="AA" crs:MaskValue="1" crs:Version="2"/>
        </rdf:li>"#,
    );
    let gradient = correction(
        GRADIENT_ID,
        "Sky",
        "\n      ns1:LumRangeMin=\"0.4\"\n      ns1:LumRangeMax=\"0.9\"",
        r#"        <rdf:li>
         <rdf:Description crs:What="Mask/Gradient" crs:FullX="0.5" crs:FullY="0.1" crs:ZeroX="0.5" crs:ZeroY="0.45" crs:MaskActive="true" crs:MaskBlendMode="0" crs:MaskInverted="false" crs:MaskName="Linear Gradient 2" crs:MaskSyncID="BB" crs:MaskValue="1"/>
        </rdf:li>"#,
    );
    let brush = correction(
        BRUSH_ID,
        "Dodge",
        "",
        r#"        <rdf:li>
         <rdf:Description crs:What="Mask/Aggregate" crs:MaskActive="true" crs:MaskBlendMode="0" crs:MaskInverted="false" crs:MaskName="Dodge" crs:MaskSyncID="CC" crs:MaskValue="1">
          <crs:Masks>
           <rdf:Seq>
            <rdf:li>
             <rdf:Description crs:What="Mask/Paint" crs:MaskActive="true" crs:MaskBlendMode="0" crs:MaskInverted="false" crs:MaskSyncID="D1" crs:MaskValue="0.8" crs:Radius="0.05" crs:Flow="1" crs:CenterWeight="0">
              <crs:Dabs>
               <rdf:Seq>
                <rdf:li>f 1.0000</rdf:li>
                <rdf:li>d 0.200000 0.700000</rdf:li>
                <rdf:li>d 0.250000 0.700000</rdf:li>
                <rdf:li>d 0.300000 0.700000</rdf:li>
               </rdf:Seq>
              </crs:Dabs>
             </rdf:Description>
            </rdf:li>
            <rdf:li>
             <rdf:Description crs:What="Mask/Paint" crs:MaskActive="true" crs:MaskBlendMode="1" crs:MaskInverted="false" crs:MaskSyncID="D2" crs:MaskValue="1" crs:Radius="0.02" crs:Flow="0.5" crs:CenterWeight="0.5">
              <crs:Dabs>
               <rdf:Seq>
                <rdf:li>f 0.5000</rdf:li>
                <rdf:li>h 0.5000</rdf:li>
                <rdf:li>d 0.250000 0.700000</rdf:li>
               </rdf:Seq>
              </crs:Dabs>
             </rdf:Description>
            </rdf:li>
           </rdf:Seq>
          </crs:Masks>
         </rdf:Description>
        </rdf:li>"#,
    );
    let ai = correction(
        AI_ID,
        "Subject",
        &format!(
            "\n      ns1:AIMaskVersion=\"1\"\n      ns1:AIMaskWidth=\"32\"\n      ns1:AIMaskHeight=\"16\"\n      ns1:AIMaskOrientation=\"1\"\n      ns1:AIMaskTarget=\"subject\"\n      ns1:AIMaskPNG=\"{}\"",
            ai_png_b64()
        ),
        r#"        <rdf:li>
         <rdf:Description ns1:What="Mask/AISelection" ns1:Inverted="False" ns1:Version="1"/>
        </rdf:li>"#,
    );
    let ellipse_default = r#"        <rdf:li>
         <rdf:Description crs:What="Mask/CircularGradient" crs:Top="0.4" crs:Left="0.35" crs:Bottom="0.6" crs:Right="0.65" crs:Angle="0" crs:Feather="50" crs:Flipped="true" crs:MaskActive="true" crs:MaskBlendMode="0" crs:MaskInverted="false" crs:MaskValue="1" crs:Version="2"/>
        </rdf:li>"#;
    let lut = correction(
        LUT_ID,
        "Film look",
        &format!(
            "\n      ns1:FullFrame=\"True\"\n      ns1:ColorTransformMode=\"lut\"\n      ns1:LUTName=\"look.cube\"\n      ns1:LUTData=\"{}\"\n      ns1:CSTInput=\"linearSRGB\"\n      ns1:CSTOutput=\"linearSRGB\"",
            base64::engine::general_purpose::STANDARD.encode(CUBE)
        ),
        ellipse_default,
    );
    let cst = correction(
        CST_ID,
        "To P3",
        "\n      ns1:FullFrame=\"True\"\n      ns1:ColorTransformMode=\"cst\"\n      ns1:CSTInput=\"linearSRGB\"\n      ns1:CSTOutput=\"linearDisplayP3\"",
        ellipse_default,
    );
    let unknown = r#"    <rdf:li>
     <rdf:Description crs:CorrectionActive="true" crs:CorrectionAmount="1" crs:CorrectionSyncID="7A1B2C3D4E5F40718293A4B5C6D7E8F9" crs:What="Correction" crs:LocalSaturation="-0.3">
      <crs:CorrectionMasks>
       <rdf:Seq>
        <rdf:li>
         <rdf:Description crs:What="Mask/RangeMask" crs:MaskActive="true" crs:MaskValue="1"/>
        </rdf:li>
       </rdf:Seq>
      </crs:CorrectionMasks>
     </rdf:Description>
    </rdf:li>
"#;
    format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    xmlns:ns1="http://aagedal.me/ns/photo/1.0/"
   crs:Version="15.4"
   crs:ProcessVersion="15.4"
   crs:HasSettings="True"
   crs:AlreadyApplied="False"
   crs:CompatibleVersion="234881024"
   crs:Exposure2012="+0.30"
   photoshop:Headline="Synthetic layers"
   ns1:AnonymizerAmount="40.0"
   ns1:AnonymizerMosaic="True"
   ns1:AnonymizerMosaicSize="44.0"
   ns1:AnonymizerSeed="1234">
   <crs:MaskGroupBasedCorrections>
    <rdf:Seq>
{ellipse}{gradient}{brush}{ai}{lut}{cst}{unknown}    </rdf:Seq>
   </crs:MaskGroupBasedCorrections>
   <ns1:WatermarkLayers>
    <rdf:Bag>
     <rdf:li>
      <rdf:Description ns1:ID="{WM_ID}" ns1:Name="Byline" ns1:Enabled="True" ns1:AssetID="{WM_ASSET}" ns1:CenterX="0.850000" ns1:CenterY="0.900000" ns1:SizeDimension="width" ns1:SizeUnit="percent" ns1:SizeValue="15.0000" ns1:MarginUnit="percent" ns1:MarginValue="5.0000" ns1:Opacity="0.8000"/>
     </rdf:li>
    </rdf:Bag>
   </ns1:WatermarkLayers>
   <ns1:LayerOrder>
    <rdf:Bag>
     <rdf:li>mask:{e}</rdf:li>
     <rdf:li>global</rdf:li>
     <rdf:li>mask:{g}</rdf:li>
     <rdf:li>watermark:{WM_ID}</rdf:li>
    </rdf:Bag>
   </ns1:LayerOrder>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>
"#,
        e = dashed(ELLIPSE_ID),
        g = dashed(GRADIENT_ID),
    )
}

const PHOTO: &str = "/synthetic/IMG_0001.CR3";
const SIDECAR: &str = "/synthetic/IMG_0001.xmp";

fn read(xml: &str, w: u32, h: u32, orientation: u16) -> (PhotoMetadata, EditSettings) {
    let parsed = parse_xmp(xml);
    let mut e = parsed.edits.expect("develop settings");
    let tech = TechnicalMeta { width: w, height: h, orientation, ..Default::default() };
    attach_read_context(&mut e, Path::new(PHOTO), Path::new(SIDECAR), &tech);
    (parsed.metadata, e)
}

fn write(xml: &str, meta: &PhotoMetadata, e: &EditSettings) -> String {
    let planned = edits_for_carrier(Path::new(PHOTO), Path::new(SIDECAR), Some(e), true, || None)
        .expect("a develop change to write");
    serialize_xmp_preserving(Some(xml), meta, Some(&planned))
}

/// The `rdf:li` in `xml` whose text contains `marker`.
fn li_containing<'a>(xml: &'a str, marker: &str) -> &'a str {
    let at = xml.find(marker).unwrap_or_else(|| panic!("{marker} not in:\n{xml}"));
    let start = xml[..at].rfind("<rdf:li>").unwrap();
    // The correction's own closing tag: the first `</rdf:li>` at the opening's indentation.
    let indent = &xml[xml[..start].rfind('\n').unwrap() + 1..start];
    let close = format!("\n{indent}</rdf:li>");
    let end = xml[start..].find(&close).unwrap() + start + close.len();
    &xml[start..end]
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn swiftui_corrections_import_as_layers() {
    let (_, e) = read(&swift_packet(), 3000, 2000, 1);
    let kinds: Vec<MaskKind> = e.layers.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        [MaskKind::Radial, MaskKind::Linear, MaskKind::Brush, MaskKind::AiMask, MaskKind::Lut, MaskKind::Global]
    );
    let ellipse = &e.layers[0];
    assert_eq!(ellipse.id.sync_id(), ELLIPSE_ID);
    assert_eq!(ellipse.name, "Face light");
    assert!(close(ellipse.exposure, 1.0, 1e-6));
    assert!(close(ellipse.contrast, 10.0, 1e-6));
    assert!(close(ellipse.cx, 0.4, 1e-6) && close(ellipse.cy, 0.4, 1e-6));
    assert!(close(ellipse.rotation, 20.0, 1e-4), "{}", ellipse.rotation);
    assert!(close(ellipse.feather, 0.4, 1e-6));
    assert!(!ellipse.inverted);
    let (ax, ay) = true_radii(0.1, 0.2, 20.0, 1.5);
    assert!(close(ellipse.rx, ax as f32, 1e-5) && close(ellipse.ry, ay as f32, 1e-5));
    let anon = ellipse.anonymizer_settings().expect("mask anonymizer");
    assert_eq!(anon.blur_enabled, Some(true));

    let gradient = &e.layers[1];
    assert!(close(gradient.y0, 0.1, 1e-6) && close(gradient.y1, 0.45, 1e-6));
    assert!(close(gradient.lum_range_min, 0.4, 1e-6));
    assert_eq!(gradient.lum_feather_low, Some(0.1));

    let brush = &e.layers[2];
    assert_eq!(brush.dabs.len(), 4);
    assert_eq!(brush.dabs.iter().map(|d| d.stroke).collect::<Vec<_>>(), [1, 1, 1, 2]);
    assert!(brush.dabs[3].erase && close(brush.dabs[3].hardness, 0.5, 1e-6));
    assert!(close(brush.dabs[0].density, 0.8, 1e-6));
    // 5% of the 3000 px long edge on a 2000 px short side.
    assert!(close(brush.dabs[0].radius, 0.075, 1e-6), "{}", brush.dabs[0].radius);

    let ai = &e.layers[3];
    let alpha = ai.ai_mask.as_ref().expect("AI matte");
    assert!(alpha.sample(0.2, 0.5) > 0.95 && alpha.sample(0.8, 0.5) < 0.05);
    assert_eq!(ai.ai_target, Some(crate::ai_masking::AiMaskTarget::Subject));

    let lut = &e.layers[4];
    let path = lut.lut_path.as_deref().expect("cached LUT");
    assert_eq!(std::fs::read_to_string(path).unwrap(), CUBE);
    let cst = &e.layers[5];
    assert!(cst.swift.as_ref().unwrap().color_transform.as_ref().unwrap().is_cst());

    let order: Vec<LayerRef> = e.layer_order.clone();
    assert_eq!(order[1], LayerRef::Global);
    assert_eq!(order[0], LayerRef::Mask(e.layers[0].id));
    let anon = e.anonymizer.as_ref().expect("global anonymizer");
    assert_eq!(anon.mosaic_enabled, Some(true));
    assert_eq!(anon.seed, Some(1234));

    let wm = e.watermarks.iter().find(|w| w.library.is_some()).expect("library watermark");
    let lib = wm.library.as_ref().unwrap();
    assert_eq!(wm.id.to_string(), WM_ID);
    assert!((lib.center_x - 0.85).abs() < 1e-9 && (lib.size_value - 15.0).abs() < 1e-9);
    assert_eq!(lib.canvas_px, Some((3000, 2000)));

    // Only the RangeMask correction is left unshown.
    let notice = crate::develop_fidelity::develop_notice(&e).unwrap();
    assert!(notice.contains("1 mask of an unsupported kind"), "{notice}");
    assert!(!notice.contains("anonymizer"), "{notice}");

    // What renders differently here is flagged for the inspector badge and the export warning.
    let n = crate::develop_fidelity::check(&e);
    assert_eq!(n.color_transforms, 1, "{n:?}");
    assert_eq!(n.missing_luts, 0, "{n:?}");
    assert_eq!(n.missing_watermarks, 1, "the synthetic asset isn't in the library: {n:?}");
    assert_eq!(n.masks_before_global, 1, "{n:?}");
    assert_eq!(n.watermarks_under_masks, 1, "masks the order doesn't name go on top: {n:?}");
    let cst = e.layers.iter().find(|l| crate::develop_fidelity::is_color_transform(l)).unwrap();
    assert!(crate::develop_fidelity::layer_note(cst).is_some());
    let report = crate::develop_fidelity::export_report([&e, &EditSettings::default()]);
    assert_eq!(report.photos, 1);
    assert!(report.summary_line().contains("color space transform"), "{}", report.summary_line());
}

#[test]
fn unchanged_layers_and_unknown_corrections_are_written_back_byte_for_byte() {
    let xml = swift_packet();
    let (meta, mut e) = read(&xml, 3000, 2000, 1);
    e.layers[1].exposure = -0.5;
    let out = write(&xml, &meta, &e);

    for id in [ELLIPSE_ID, BRUSH_ID, AI_ID, LUT_ID, CST_ID, "7A1B2C3D4E5F40718293A4B5C6D7E8F9"] {
        let marker = format!("crs:CorrectionSyncID=\"{id}\"");
        assert_eq!(li_containing(&out, &marker).trim(), li_containing(&xml, &marker).trim(), "{id}");
    }
    let edited = li_containing(&out, GRADIENT_ID);
    assert!(edited.contains("crs:LocalExposure2012=\"-0.125\""), "{edited}");
    assert!(edited.contains("aaphoto:LumRangeMin=\"0.4\""), "{edited}");
    assert!(edited.contains("crs:What=\"Mask/Gradient\""), "{edited}");
    // Masks keep their order, the unknown correction comes last.
    let pos = |m: &str| out.find(m).unwrap();
    assert!(pos(ELLIPSE_ID) < pos(GRADIENT_ID) && pos(GRADIENT_ID) < pos(BRUSH_ID));
    assert!(pos(CST_ID) < pos("Mask/RangeMask"));
    assert_eq!(out.matches("<crs:MaskGroupBasedCorrections>").count(), 1);
    assert!(out.contains("crs:CompatibleVersion=\"234881024\""));
    assert_eq!(out.matches("CompatibleVersion").count(), 1);
    // The watermark entry is unchanged; the order is re-sanitized.
    let wm = format!("ns1:ID=\"{WM_ID}\"");
    assert_eq!(li_containing(&out, &wm).trim(), li_containing(&xml, &wm).trim());
    assert!(out.contains(&format!("<rdf:li>watermark:{WM_ID}</rdf:li>")), "{out}");
    assert!(!out.contains("apa:LayersJson"));
    // The untouched global anonymizer is preserved as it was.
    assert!(out.contains("ns1:AnonymizerSeed=\"1234\""), "{out}");

    let again = parse_xmp(&out).edits.unwrap();
    assert_eq!(again.layers.len(), 6);
    assert!(close(again.layers[1].exposure, -0.5, 1e-6));
    assert_eq!(again.layers.iter().map(|l| l.id).collect::<Vec<_>>(), e.layers.iter().map(|l| l.id).collect::<Vec<_>>());
    assert_eq!(again.layer_order, e.layer_order);
    assert_eq!(again.anonymizer, e.anonymizer);
}

#[test]
fn deleting_every_modeled_mask_keeps_the_unknown_correction() {
    let xml = swift_packet();
    let (meta, mut e) = read(&xml, 3000, 2000, 1);
    e.layers.clear();
    let out = write(&xml, &meta, &e);
    let marker = "crs:CorrectionSyncID=\"7A1B2C3D4E5F40718293A4B5C6D7E8F9\"";
    assert_eq!(li_containing(&out, marker).trim(), li_containing(&xml, marker).trim());
    assert!(!out.contains(ELLIPSE_ID) && !out.contains(AI_ID));
    let again = parse_xmp(&out).edits.unwrap();
    assert!(again.layers.is_empty());
}

#[test]
fn a_mask_swiftui_added_after_the_read_survives_a_rust_layer_edit() {
    let xml = swift_packet();
    let (meta, mut e) = read(&xml, 3000, 2000, 1);
    // SwiftUI appends a correction meanwhile.
    let extra = correction(
        "8A1B2C3D4E5F40718293A4B5C6D7E8F9",
        "Late",
        "",
        r#"        <rdf:li>
         <rdf:Description crs:What="Mask/Gradient" crs:FullX="0.1" crs:FullY="0.1" crs:ZeroX="0.2" crs:ZeroY="0.2"/>
        </rdf:li>"#,
    );
    let changed = xml.replace("    </rdf:Seq>\n   </crs:MaskGroupBasedCorrections>", &format!("{extra}    </rdf:Seq>\n   </crs:MaskGroupBasedCorrections>"));
    assert_ne!(changed, xml);
    e.layers[0].exposure = 2.0;
    let out = write(&changed, &meta, &e);
    assert!(out.contains("8A1B2C3D4E5F40718293A4B5C6D7E8F9"), "{out}");
}

#[test]
fn rust_layers_encode_in_swiftui_form_and_read_back() {
    let mut e = EditSettings::default();
    let mut radial = MaskLayer::new(LayerId::new(), MaskKind::Radial, "Radial".into());
    (radial.cx, radial.cy, radial.rx, radial.ry, radial.rotation) = (0.3, 0.6, 0.2, 0.1, 30.0);
    radial.exposure = 1.5;
    radial.inverted = true;
    radial.set_anonymizer(Some(crate::anonymizer::AnonymizerSettings::redact_defaults(77)));
    let mut boxed = MaskLayer::new(LayerId::new(), MaskKind::Box, "Box".into());
    boxed.corner_radius = 0.25;
    boxed.lum_range_min = 0.2;
    boxed.lum_range_max = 0.8;
    let mut linear = MaskLayer::new(LayerId::new(), MaskKind::Linear, "Linear".into());
    (linear.x0, linear.y0, linear.x1, linear.y1) = (0.1, 0.2, 0.7, 0.9);
    let mut brush = MaskLayer::new(LayerId::new(), MaskKind::Brush, "Brush".into());
    let dab = |x: f32, stroke: u32, erase: bool| BrushDab {
        x,
        y: 0.5,
        radius: 0.06,
        hardness: 0.25,
        flow: 0.75,
        erase,
        stroke,
        density: 0.9,
    };
    brush.dabs = vec![dab(0.2, 1, false), dab(0.3, 1, false), dab(0.25, 2, true)];
    let mut global = MaskLayer::new(LayerId::new(), MaskKind::Global, "Global 2".into());
    global.saturation = -20.0;
    e.layers = vec![radial, boxed, linear, brush, global];
    e.rotation_quarter_turns = 1;
    e.flip_horizontal = true;
    e.straighten_degrees = 4.0;
    e.layer_order = vec![LayerRef::Mask(e.layers[0].id), LayerRef::Global];

    let tech = TechnicalMeta { width: 4000, height: 3000, orientation: 6, ..Default::default() };
    let geom = crate::metadata::develop_xmp::DevelopGeometry::from_technical(&tech).unwrap();
    let mut plan_e = e.clone();
    let mut plan = crate::metadata::develop_xmp::WritePlan::full(true, Some(geom));
    plan.restrict_to_carried(&plan_e);
    plan_e.xmp_provenance.set_plan(Some(plan));
    let out = serialize_xmp_preserving(None, &PhotoMetadata::default(), Some(&plan_e));
    assert!(out.contains("aaphoto:GlobalLayerIndex=\"1\""), "{out}");
    assert!(out.contains("aaphoto:CornerRadius=\"0.25\""), "{out}");
    assert!(out.contains("aaphoto:FullFrame=\"True\""));
    assert!(out.contains("crs:What=\"Mask/Paint\""));
    assert!(out.contains("aaphoto:AnonymizerSeed=\"77\""), "{out}");
    assert!(!out.contains("LayersJson"));

    let mut back = parse_xmp(&out).edits.unwrap();
    attach_read_context(&mut back, Path::new("/synthetic/rot.jpg"), Path::new("/synthetic/rot.jpg"), &tech);
    assert_eq!(back.layers.len(), 5);
    let (a, b) = (&e.layers[0], &back.layers[0]);
    assert_eq!(a.id, b.id);
    assert!(close(a.cx, b.cx, 1e-5) && close(a.cy, b.cy, 1e-5), "{a:?}\n{b:?}");
    assert!(close(a.rx, b.rx, 1e-5) && close(a.ry, b.ry, 1e-5), "{} {} / {} {}", a.rx, a.ry, b.rx, b.ry);
    assert!(close(a.rotation, b.rotation, 1e-3), "{} vs {}", a.rotation, b.rotation);
    assert!(close(a.exposure, b.exposure, 1e-6) && b.inverted);
    assert_eq!(a.anonymizer_settings(), b.anonymizer_settings());
    assert_eq!(back.layers[1].kind, MaskKind::Box);
    assert!(close(back.layers[1].corner_radius, 0.25, 1e-6));
    assert!(close(back.layers[1].lum_range_min, 0.2, 1e-6));
    let (la, lb) = (&e.layers[2], &back.layers[2]);
    for (x, y) in [(la.x0, lb.x0), (la.y0, lb.y0), (la.x1, lb.x1), (la.y1, lb.y1)] {
        assert!(close(x, y, 1e-5), "{la:?}\n{lb:?}");
    }
    let (ba, bb) = (&e.layers[3], &back.layers[3]);
    assert_eq!(bb.dabs.len(), 3);
    for (da, db) in ba.dabs.iter().zip(&bb.dabs) {
        assert!(close(da.x, db.x, 1e-5) && close(da.y, db.y, 1e-5), "{da:?} {db:?}");
        assert!(close(da.radius, db.radius, 1e-5), "{da:?} {db:?}");
        assert_eq!((da.stroke, da.erase), (db.stroke, db.erase));
        assert!(close(da.density, db.density, 1e-6) && close(da.flow, db.flow, 1e-6));
    }
    assert_eq!(back.layers[4].kind, MaskKind::Global);
    assert!(close(back.layers[4].saturation, -20.0, 1e-6));
    assert_eq!(back.layer_order, vec![LayerRef::Mask(e.layers[0].id), LayerRef::Global, LayerRef::Mask(e.layers[1].id), LayerRef::Mask(e.layers[2].id), LayerRef::Mask(e.layers[3].id), LayerRef::Mask(e.layers[4].id)]);
}

#[test]
fn frames_round_trip_for_every_orientation_turn_flip_and_straighten() {
    for orientation in 1..=8u16 {
        for turns in 0..4u8 {
            for (flip_h, flip_v) in [(false, false), (true, false), (false, true), (true, true)] {
                for straighten in [0.0f32, 6.5] {
                    let e = EditSettings {
                        rotation_quarter_turns: turns,
                        flip_horizontal: flip_h,
                        flip_vertical: flip_v,
                        straighten_degrees: straighten,
                        ..Default::default()
                    };
                    let geom = DevelopGeometry { sensor_w: 4000, sensor_h: 2500, orientation };
                    let map = CanvasMap::new(geom, &e);
                    let p = (0.31, 0.72);
                    let q = map.canvas_to_sensor(map.sensor_to_canvas(p));
                    assert!((p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9);
                    let sensor = Ellipse { cx: 0.4, cy: 0.55, ax: 0.12, ay: 0.2, rot: 17.0 };
                    let canvas = map.ellipse_to_canvas(orient_ellipse(sensor, orientation));
                    let display = canonical_ellipse(map.ellipse_to_display(canvas), map.display_aspect());
                    let back = canonical_ellipse(orient_ellipse(display, inverse_orientation(orientation)), map.sensor_aspect);
                    let ctx = format!("o{orientation} t{turns} f{flip_h}{flip_v} s{straighten}: {sensor:?} -> {back:?}");
                    assert!((sensor.cx - back.cx).abs() < 1e-9 && (sensor.cy - back.cy).abs() < 1e-9, "{ctx}");
                    assert!((sensor.ax - back.ax).abs() < 1e-9 && (sensor.ay - back.ay).abs() < 1e-9, "{ctx}");
                    assert!((sensor.rot - back.rot).abs() < 1e-7, "{ctx}");
                }
            }
        }
    }
}

#[test]
fn ellipse_display_frame_matches_swiftui_for_rotated_photos() {
    // SwiftUI: an orientation-6 photo's sensor ellipse centred at (0.3, 0.2) shows at (0.8, 0.3)
    // with its axes swapped.
    let geom = DevelopGeometry { sensor_w: 4000, sensor_h: 3000, orientation: 6 };
    let map = CanvasMap::new(geom, &EditSettings::default());
    let sensor = Ellipse { cx: 0.3, cy: 0.2, ax: 0.1, ay: 0.05, rot: 0.0 };
    let c = map.ellipse_to_canvas(orient_ellipse(sensor, 6));
    assert!((c.cx - 0.8).abs() < 1e-9 && (c.cy - 0.3).abs() < 1e-9);
    assert!((c.ax - 0.05).abs() < 1e-9 && (c.ay - 0.1).abs() < 1e-9);
}

#[test]
fn acr_numbers_and_dabs_match_swiftui_formatting() {
    assert_eq!(acr_num(1.0), "1");
    assert_eq!(acr_num(-0.125), "-0.125");
    assert_eq!(acr_num(0.1 + 0.2), "0.3");
    assert_eq!(acr_num(1.0 / 3.0), "0.333333");
    let dabs = encode_dabs(&[(0.1, 0.2, 1.0, 0.0), (0.2, 0.2, 1.0, 0.5), (0.3, 0.2, 0.5, 0.5)]);
    assert_eq!(dabs, ["f 1.0000", "d 0.100000 0.200000", "h 0.5000", "d 0.200000 0.200000", "f 0.5000", "d 0.300000 0.200000"]);
    let parsed = parse_dabs(&dabs.iter().map(String::as_str).collect::<Vec<_>>(), 1.0, 0.0);
    assert_eq!(parsed, vec![(0.1, 0.2, 1.0, 0.0), (0.2, 0.2, 1.0, 0.5), (0.3, 0.2, 0.5, 0.5)]);
}

#[test]
fn a_new_library_watermark_is_written_with_a_layer_order() {
    let mut e = EditSettings::default();
    let asset = uuid::Uuid::parse_str(WM_ASSET).unwrap();
    let wm = crate::edits::WatermarkLayer {
        name: "Logo".into(),
        opacity: 0.5,
        library: Some(crate::swift_watermarks::LibraryWatermark {
            asset_id: asset,
            center_x: 0.25,
            center_y: 0.75,
            ..Default::default()
        }),
        ..Default::default()
    };
    e.watermarks.push(wm.clone());
    e.watermarks.push(crate::edits::WatermarkLayer::default());
    let mut planned = e.clone();
    let mut plan = crate::metadata::develop_xmp::WritePlan::full(false, Some(DevelopGeometry { sensor_w: 600, sensor_h: 400, orientation: 8 }));
    plan.restrict_to_carried(&planned);
    planned.xmp_provenance.set_plan(Some(plan));
    let out = serialize_xmp_preserving(None, &PhotoMetadata::default(), Some(&planned));
    // Orientation 8 stores the centre in the sensor frame.
    let (sx, sy) = map_point(0.25, 0.75, 6);
    assert!(out.contains(&format!("aaphoto:CenterX=\"{sx:.6}\"")), "{out}");
    assert!(out.contains(&format!("aaphoto:CenterY=\"{sy:.6}\"")), "{out}");
    assert!(out.contains(&format!("<rdf:li>watermark:{}</rdf:li>", wm.id)), "{out}");
    assert!(out.contains("<rdf:li>global</rdf:li>"));
    // This app's own watermark stays in apa:WatermarksJson, without the library one.
    let json_at = out.find("apa:WatermarksJson").expect("own watermark json");
    assert!(!out[json_at..].split('"').nth(1).unwrap().contains(WM_ASSET));

    let mut back = parse_xmp(&out).edits.unwrap();
    let tech = TechnicalMeta { width: 600, height: 400, orientation: 8, ..Default::default() };
    attach_read_context(&mut back, Path::new("/synthetic/wm.jpg"), Path::new("/synthetic/wm.jpg"), &tech);
    let lib = back.watermarks.iter().find_map(|w| w.library.as_ref()).unwrap();
    assert!((lib.center_x - 0.25).abs() < 1e-6 && (lib.center_y - 0.75).abs() < 1e-6);
    assert_eq!(back.watermarks.len(), 2);
}

#[test]
fn imported_masks_render_where_swiftui_put_them() {
    let (_, mut e) = read(&swift_packet(), 60, 40, 1);
    // Keep only the ellipse (+1 EV) and drop its anonymizer for a clean brightness check.
    e.layers.truncate(1);
    e.layers[0].set_anonymizer(None);
    e.layers[0].contrast = 0.0;
    e.anonymizer = None;
    e.watermarks.clear();
    e.exposure = 0.0;
    let img = crate::edits::LinearImage::new(60, 40, vec![0.18; 60 * 40 * 3]);
    let rgb = img.render_rgb8(&e);
    let px = |x: usize, y: usize| rgb[(y * 60 + x) * 3] as i32;
    // Ellipse centre (0.4, 0.4) is brightened; the far corner isn't.
    assert!(px(24, 16) > px(58, 38) + 20, "{} vs {}", px(24, 16), px(58, 38));
}

/// Local check against real sidecars (never committed): `APA_REAL_XMP_DIR=<copies> cargo test
/// real_xmp_layers -- --nocapture`. Every modeled correction must re-encode and read back as
/// the same layer.
#[test]
fn real_xmp_layers_round_trip_if_env_provided() {
    let Ok(dir) = std::env::var("APA_REAL_XMP_DIR") else { return };
    let mut files = 0;
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    let mut preserved = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("xmp") {
            continue;
        }
        let Ok(xml) = std::fs::read_to_string(&path) else { continue };
        let packet = read_packet(&xml);
        if packet.corrections.is_empty() && packet.watermarks.is_empty() {
            continue;
        }
        files += 1;
        let Some(e) = parse_xmp(&xml).edits else { panic!("{}: no edits", path.display()) };
        let chain = import_chain(&packet, None, &e);
        preserved += chain.preserved_corrections;
        assert_eq!(chain.layers.len() + chain.preserved_corrections, packet.corrections.len(), "{}", path.display());
        for l in &e.layers {
            *kinds.entry(format!("{:?}", l.kind)).or_default() += 1;
        }
        // Force a re-encode of every layer and read it back.
        let mut planned = e.clone();
        let mut plan = crate::metadata::develop_xmp::WritePlan::full(true, None);
        plan.restrict_to_carried(&planned);
        planned.xmp_provenance.set_plan(Some(plan));
        let out = serialize_xmp_preserving(Some(&xml), &PhotoMetadata::default(), Some(&planned));
        let back = parse_xmp(&out).edits.unwrap();
        assert_eq!(back.layers.len(), e.layers.len(), "{}", path.display());
        for (a, b) in e.layers.iter().zip(&back.layers) {
            let ctx = format!("{} {:?}", path.display(), a.kind);
            assert_eq!((a.id, a.kind, a.enabled, a.inverted), (b.id, b.kind, b.enabled, b.inverted), "{ctx}");
            assert!(close(a.exposure, b.exposure, 1e-4) && close(a.opacity, b.opacity, 1e-5), "{ctx}");
            assert!(close(a.cx, b.cx, 1e-5) && close(a.cy, b.cy, 1e-5), "{ctx}");
            assert!(close(a.rx, b.rx, 1e-4) && close(a.ry, b.ry, 1e-4), "{ctx} {} {} / {} {}", a.rx, a.ry, b.rx, b.ry);
            assert!(close(a.x0, b.x0, 1e-5) && close(a.y1, b.y1, 1e-5), "{ctx}");
            assert_eq!(a.dabs.len(), b.dabs.len(), "{ctx}");
            assert_eq!(a.anonymizer_settings(), b.anonymizer_settings(), "{ctx}");
            assert_eq!(a.ai_mask.is_some(), b.ai_mask.is_some(), "{ctx}");
        }
        assert_eq!(back.anonymizer, e.anonymizer, "{}", path.display());
        assert_eq!(
            back.watermarks.iter().filter(|w| w.library.is_some()).count(),
            e.watermarks.iter().filter(|w| w.library.is_some()).count()
        );
    }
    eprintln!("real XMP: {files} files, layers {kinds:?}, {preserved} preserved corrections");
}

#[test]
fn reordering_and_duplicating_layers_follow_swiftui() {
    let a = MaskLayer::new(LayerId::new(), MaskKind::Radial, "A".into());
    let b = MaskLayer::new(LayerId::new(), MaskKind::Linear, "B".into());
    let c = MaskLayer::new(LayerId::new(), MaskKind::Box, "C".into());
    let (ia, ib, ic) = (a.id, b.id, c.id);

    // Without a stored order only the masks move.
    let mut e = EditSettings { layers: vec![a.clone(), b.clone(), c.clone()], ..Default::default() };
    assert!(reorder_layer(&mut e, LayerRef::Mask(ic), LayerRef::Mask(ia)));
    assert_eq!(e.layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![ic, ia, ib]);
    assert!(e.layer_order.is_empty());
    assert!(!reorder_layer(&mut e, LayerRef::Mask(ia), LayerRef::Mask(ia)));

    // A SwiftUI order with a library watermark between masks keeps its slots.
    let wm = crate::edits::WatermarkLayer {
        library: Some(crate::swift_watermarks::LibraryWatermark::default()),
        ..Default::default()
    };
    let iw = wm.id;
    let mut e = EditSettings {
        layers: vec![a, b, c],
        watermarks: vec![wm],
        layer_order: vec![LayerRef::Global, LayerRef::Mask(ia), LayerRef::Watermark(iw), LayerRef::Mask(ib), LayerRef::Mask(ic)],
        ..Default::default()
    };
    assert!(reorder_layer(&mut e, LayerRef::Mask(ic), LayerRef::Mask(ia)));
    assert_eq!(
        e.layer_order,
        vec![LayerRef::Global, LayerRef::Mask(ic), LayerRef::Mask(ia), LayerRef::Watermark(iw), LayerRef::Mask(ib)]
    );
    assert_eq!(e.layers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![ic, ia, ib]);
    assert_eq!(resolved_order(&e), e.layer_order);

    // A duplicate goes right after its source, as SwiftUI's Duplicate and Link do.
    let dup = LayerId::new();
    let mut copy = e.layers[1].clone();
    copy.id = dup;
    e.layers.insert(2, copy);
    insert_after_in_order(&mut e, ia, dup);
    assert_eq!(
        resolved_order(&e),
        vec![
            LayerRef::Global,
            LayerRef::Mask(ic),
            LayerRef::Mask(ia),
            LayerRef::Mask(dup),
            LayerRef::Watermark(iw),
            LayerRef::Mask(ib)
        ]
    );
}
