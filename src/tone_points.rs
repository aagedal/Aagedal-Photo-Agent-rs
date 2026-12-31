//! Tone curves with any number of points, as SwiftUI and ACR store them.
//!
//! This app's curve editor has five fixed-x points (`EditSettings::tone_curve*`). A curve read
//! from XMP keeps its full point list here as well; while the five-point curve still equals
//! the list's sample at those x positions (the user hasn't reshaped it here), the full list is
//! the curve: it is rendered and written back unchanged.

use crate::edits::{CurveChannel, DEFAULT_TONE_CURVE, EditSettings};
use serde::{Deserialize, Serialize};

/// Full point lists per channel, `[x, y]` in `0..=1`, sorted by x.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ToneCurvePoints {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub master: Option<Vec<[f32; 2]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub red: Option<Vec<[f32; 2]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub green: Option<Vec<[f32; 2]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blue: Option<Vec<[f32; 2]>>,
}

impl ToneCurvePoints {
    pub fn channel(&self, ch: CurveChannel) -> Option<&[[f32; 2]]> {
        match ch {
            CurveChannel::Rgb => self.master.as_deref(),
            CurveChannel::Red => self.red.as_deref(),
            CurveChannel::Green => self.green.as_deref(),
            CurveChannel::Blue => self.blue.as_deref(),
        }
    }

    pub fn channel_mut(&mut self, ch: CurveChannel) -> &mut Option<Vec<[f32; 2]>> {
        match ch {
            CurveChannel::Rgb => &mut self.master,
            CurveChannel::Red => &mut self.red,
            CurveChannel::Green => &mut self.green,
            CurveChannel::Blue => &mut self.blue,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.master.is_none() && self.red.is_none() && self.green.is_none() && self.blue.is_none()
    }
}

/// ACR `"x, y"` pairs (0–255) → sorted, normalized points (SwiftUI `ToneCurvePoint(acr255:)`).
pub fn from_acr(pairs: &[(f32, f32)]) -> Option<Vec<[f32; 2]>> {
    if pairs.len() < 2 {
        return None;
    }
    let norm = |v: f32| if v.is_finite() { (v / 255.0).clamp(0.0, 1.0) } else if v > 0.0 { 1.0 } else { 0.0 };
    let mut pts: Vec<[f32; 2]> = pairs.iter().map(|&(x, y)| [norm(x), norm(y)]).collect();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    Some(pts)
}

/// SwiftUI `serializeToneCurvePoints`: `"x, y"` on the 0–255 scale.
pub fn to_acr(points: &[[f32; 2]]) -> Vec<String> {
    let scaled = |v: f32| (v.clamp(0.0, 1.0) as f64 * 255.0).round() as i64;
    points.iter().map(|p| format!("{}, {}", scaled(p[0]), scaled(p[1]))).collect()
}

/// SwiftUI `isIdentityToneCurve`: every point on the diagonal.
pub fn is_identity(points: &[[f32; 2]]) -> bool {
    points.iter().all(|p| (p[0] - p[1]).abs() < 1e-3)
}

/// SwiftUI `ToneCurveGenerator.evaluateCatmullRom`: a Fritsch–Carlson monotone cubic through
/// sorted points, clamped to the end values.
pub fn eval(points: &[[f32; 2]], x: f32) -> f32 {
    let n = points.len();
    if n < 2 {
        return x;
    }
    let x = x as f64;
    let p = |i: usize| (points[i][0] as f64, points[i][1] as f64);
    if x <= p(0).0 {
        return p(0).1 as f32;
    }
    if x >= p(n - 1).0 {
        return p(n - 1).1 as f32;
    }
    let mut delta = vec![0.0f64; n - 1];
    let mut h = vec![0.0f64; n - 1];
    for k in 0..n - 1 {
        h[k] = p(k + 1).0 - p(k).0;
        if h[k] > 0.0 {
            delta[k] = (p(k + 1).1 - p(k).1) / h[k];
        }
    }
    let mut m = vec![0.0f64; n];
    if n == 2 {
        m[0] = delta[0];
        m[1] = delta[0];
    } else {
        m[0] = delta[0];
        for k in 1..n - 1 {
            m[k] = if delta[k - 1] * delta[k] <= 0.0 { 0.0 } else { (delta[k - 1] + delta[k]) * 0.5 };
        }
        m[n - 1] = delta[n - 2];
    }
    for k in 0..n - 1 {
        if delta[k].abs() < 1e-12 {
            m[k] = 0.0;
            m[k + 1] = 0.0;
        } else {
            let a = m[k] / delta[k];
            let b = m[k + 1] / delta[k];
            let mag = a * a + b * b;
            if mag > 9.0 {
                let s = 3.0 / mag.sqrt();
                m[k] = s * a * delta[k];
                m[k + 1] = s * b * delta[k];
            }
        }
    }
    let seg = (0..n - 1).find(|&k| x < p(k + 1).0).unwrap_or(0);
    let sh = h[seg];
    if sh <= 0.0 {
        return p(seg).1 as f32;
    }
    let t = (x - p(seg).0) / sh;
    let (t2, t3) = (t * t, t * t * t);
    let y = (2.0 * t3 - 3.0 * t2 + 1.0) * p(seg).1
        + (t3 - 2.0 * t2 + t) * sh * m[seg]
        + (-2.0 * t3 + 3.0 * t2) * p(seg + 1).1
        + (t3 - t2) * sh * m[seg + 1];
    y as f32
}

/// The five-point curve this app's editor shows for `points`.
pub fn sample_five(points: &[[f32; 2]]) -> [f32; 5] {
    DEFAULT_TONE_CURVE.map(|x| eval(points, x).clamp(0.0, 1.0))
}

/// A channel's curve as rendered and written.
#[derive(Debug, Clone, Copy)]
pub enum Curve<'a> {
    Five(&'a [f32; 5]),
    Points(&'a [[f32; 2]]),
}

impl Curve<'_> {
    pub fn eval(&self, x: f32) -> f32 {
        match self {
            Curve::Five(c) => crate::edits::eval_tone_curve(c, x),
            Curve::Points(p) => eval(p, x).clamp(0.0, 1.0),
        }
    }

    pub fn is_modified(&self) -> bool {
        match self {
            Curve::Five(c) => EditSettings::curve_is_modified(c),
            Curve::Points(p) => !is_identity(p),
        }
    }

    /// `"x, y"` (0–255) pairs for `crs:ToneCurvePV2012*`.
    pub fn acr_points(&self) -> Vec<String> {
        match self {
            Curve::Points(p) => to_acr(p),
            Curve::Five(c) => DEFAULT_TONE_CURVE
                .iter()
                .zip(c.iter())
                .map(|(&x, &y)| {
                    let xi = (x * 255.0).round() as i32;
                    let yi = (y.clamp(0.0, 1.0) * 255.0).round() as i32;
                    format!("{xi}, {yi}")
                })
                .collect(),
        }
    }
}

/// The curve of `ch` in `e`: the stored full point list while the five-point curve is still
/// its sample, else the five-point curve.
pub fn effective(e: &EditSettings, ch: CurveChannel) -> Curve<'_> {
    let five = e.curve_for_channel(ch);
    if let Some(points) = e.tone_curve_points.as_ref().and_then(|p| p.channel(ch))
        && sample_five(points) == *five
    {
        return Curve::Points(points);
    }
    Curve::Five(five)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eval_matches_swiftui_monotone_cubic() {
        let pts = [[0.0, 0.0], [0.25, 0.2], [0.5, 0.55], [0.75, 0.8], [1.0, 1.0]];
        assert!((eval(&pts, 0.5) - 0.55).abs() < 1e-6);
        assert!((eval(&pts, 0.0)).abs() < 1e-6 && (eval(&pts, 1.0) - 1.0).abs() < 1e-6);
        let mid = eval(&pts, 0.375);
        assert!(mid > 0.2 && mid < 0.55);
        // Two points: a straight line.
        assert!((eval(&[[0.0, 0.1], [1.0, 0.9]], 0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_seven_point_curve_stays_the_curve_until_reshaped() {
        let pairs = [(0.0, 0.0), (30.0, 20.0), (64.0, 60.0), (128.0, 140.0), (180.0, 200.0), (220.0, 235.0), (255.0, 255.0)];
        let pts = from_acr(&pairs).unwrap();
        assert_eq!(to_acr(&pts), ["0, 0", "30, 20", "64, 60", "128, 140", "180, 200", "220, 235", "255, 255"]);
        let mut e = EditSettings { tone_curve: sample_five(&pts), ..Default::default() };
        e.tone_curve_points = Some(ToneCurvePoints { master: Some(pts.clone()), ..Default::default() });
        assert!(matches!(effective(&e, CurveChannel::Rgb), Curve::Points(p) if p.len() == 7));
        e.tone_curve[2] += 0.05;
        assert!(matches!(effective(&e, CurveChannel::Rgb), Curve::Five(_)));
    }

    #[test]
    fn a_seven_point_curve_survives_an_edit_of_another_channel() {
        use crate::metadata::xmp::{parse_xmp, serialize_xmp_preserving};
        let seven = ["0, 0", "30, 20", "64, 60", "128, 140", "180, 200", "220, 235", "255, 255"];
        let lis: String = seven.iter().map(|p| format!("<rdf:li>{p}</rdf:li>")).collect();
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Version="15.4" crs:ToneCurveName2012="Custom">
<crs:ToneCurvePV2012><rdf:Seq>{lis}</rdf:Seq></crs:ToneCurvePV2012>
</rdf:Description></rdf:RDF></x:xmpmeta>"#
        );
        let mut e = parse_xmp(&xml).edits.unwrap();
        assert!((e.tone_curve[2] - eval(&from_acr(&[(0.0, 0.0), (30.0, 20.0), (64.0, 60.0), (128.0, 140.0), (180.0, 200.0), (220.0, 235.0), (255.0, 255.0)]).unwrap(), 0.5)).abs() < 1e-6);
        e.tone_curve_r = [0.0, 0.3, 0.55, 0.8, 1.0];
        e.xmp_provenance = Default::default();
        let out = serialize_xmp_preserving(Some(&xml), &Default::default(), Some(&e));
        let master = &out[out.find("<crs:ToneCurvePV2012>").unwrap()..out.find("</crs:ToneCurvePV2012>").unwrap()];
        for p in seven {
            assert!(master.contains(&format!("<rdf:li>{p}</rdf:li>")), "{master}");
        }
        assert!(out.contains("<crs:ToneCurvePV2012Red>"));
        let back = parse_xmp(&out).edits.unwrap();
        assert_eq!(back.tone_curve_points.unwrap().master.unwrap().len(), 7);
    }
}
