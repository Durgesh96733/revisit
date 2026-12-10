//! GST filing support (spec 5.9): GSTR-1 JSON + Excel, a GSTR-3B helper,
//! sales and credit-note registers, checks before export, filed-period
//! locking, and the "Accountant pack". Nothing is filed on the portal:
//! files are made fresh from the bills each time and never read back.
//!
//! Money stays integer paise throughout; it becomes a decimal number only
//! when written into the JSON or Excel file.

use crate::app::Core;
use crate::audit;
use crate::billing;
use crate::dates::{self, Ymd};
use crate::db::now_unix;
use crate::error::{AppError, AppResult};
use crate::gst;
use crate::reports::{self, Cell, ColKind, ExportFile, Table, col, finish};
use crate::roles::Permission;
use crate::setup::GstStatus;
use crate::tax::{self, Registration};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

// ---------------------------------------------------------------- period

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub from: Ymd,
    pub to: Ymd,
}

fn last_day(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// A return period: one calendar month, or one GST quarter (Apr–Jun,
/// Jul–Sep, Oct–Dec, Jan–Mar).
pub fn period(from: &str, to: &str) -> AppResult<Period> {
    let bad = || AppError::validation("Choose a month or a quarter.");
    let f = Ymd::parse(from).ok_or_else(bad)?;
    let t = Ymd::parse(to).ok_or_else(bad)?;
    let months = (t.y - f.y) * 12 + t.m as i64 - f.m as i64 + 1;
    if f.d != 1 || t.d != last_day(t.y, t.m) || !(months == 1 || (months == 3 && f.m % 3 == 1)) {
        return Err(bad());
    }
    let today = dates::ist_date(now_unix());
    if f > today {
        return Err(AppError::validation("That period hasn't started yet."));
    }
    Ok(Period { from: f, to: t })
}

impl Period {
    /// Return period as the portal writes it: MMYYYY of the last month.
    pub fn fp(&self) -> String {
        format!("{:02}{}", self.to.m, self.to.y)
    }
    fn label(&self) -> String {
        if self.from.m == self.to.m {
            format!("{}-{:02}", self.to.y, self.to.m)
        } else {
            format!("{}-{:02}-to-{:02}", self.from.y, self.from.m, self.to.m)
        }
    }
}

fn gst_date(iso: &str) -> String {
    let d = Ymd::parse(iso).expect("stored dates are valid");
    format!("{:02}-{:02}-{}", d.d, d.m, d.y)
}

// ---------------------------------------------------------------- documents

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    B2b,
    B2cl,
    B2cs,
}

#[derive(Debug, Clone)]
struct DocLine {
    hsn: String,
    /// Billed without a code (before GST billing checked it); `hsn` is the
    /// item's current catalog code, used for the HSN summary only.
    hsn_from_catalog: bool,
    name: String,
    qty: i64,
    rate_bp: i64,
    tot: Tot,
}

#[derive(Debug, Clone)]
struct Doc {
    id: i64,
    number: String,
    series: String,
    fy: String,
    date: String,
    total: i64,
    inter_state: bool,
    pos: String,
    buyer_gstin: Option<String>,
    buyer_name: Option<String>,
    credit: bool,
    class: Class,
    lines: Vec<DocLine>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tot {
    pub taxable_paise: i64,
    pub igst_paise: i64,
    pub cgst_paise: i64,
    pub sgst_paise: i64,
}

impl Tot {
    fn add(&mut self, o: &Tot, sign: i64) {
        self.taxable_paise += sign * o.taxable_paise;
        self.igst_paise += sign * o.igst_paise;
        self.cgst_paise += sign * o.cgst_paise;
        self.sgst_paise += sign * o.sgst_paise;
    }
    pub fn tax(&self) -> i64 {
        self.igst_paise + self.cgst_paise + self.sgst_paise
    }
}

/// The registration whose GSTIN the period's return is for.
fn period_registration(conn: &Connection, p: &Period) -> AppResult<Registration> {
    let r = tax::registration_on(conn, &p.to.iso())?;
    if r.status == GstStatus::Regular {
        return Ok(r);
    }
    // Registration ended during the period: the last regular one in it.
    tax::registrations(conn)?
        .into_iter()
        .rfind(|x| x.status == GstStatus::Regular && x.effective_from <= p.to.iso())
        .ok_or_else(|| {
            AppError::validation("You weren't registered for regular GST in this period.")
        })
}

/// Tax invoices and their credit notes in the period, under `gstin`.
fn load_docs(conn: &Connection, p: &Period, gstin: &str, home: &str) -> AppResult<Vec<Doc>> {
    let mut st = conn.prepare(
        "SELECT i.id, i.number, i.series, i.fy, i.doc_type, i.business_date, i.total_paise, i.inter_state,
                i.cancels_invoice_id, g.pos_code, g.buyer_gstin, g.buyer_name
         FROM invoices i LEFT JOIN invoice_gst g ON g.invoice_id = i.id
         WHERE i.business_date BETWEEN ?1 AND ?2 ORDER BY i.id",
    )?;
    type Row = (
        i64,
        String,
        String,
        String,
        String,
        String,
        i64,
        i64,
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = st
        .query_map(params![p.from.iso(), p.to.iso()], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
                r.get(11)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let limit = gst::config().b2cl_limit_paise;
    let mut out = Vec::new();
    for (id, number, series, fy, doc_type, date, total, inter, orig_id, pos, bg, bn) in rows {
        let credit = doc_type == "credit_note";
        let orig_total = match orig_id {
            Some(o) => {
                let (t, tot): (String, i64) = conn.query_row(
                    "SELECT doc_type, total_paise FROM invoices WHERE id = ?1",
                    [o],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                if t != "tax_invoice" {
                    continue;
                }
                tot
            }
            None if doc_type == "tax_invoice" => total,
            None => continue,
        };
        let reg = tax::registration_of_invoice(conn, id)?;
        if reg.gstin.as_deref() != Some(gstin) {
            continue;
        }
        let inter_state = inter == 1;
        let class = if bg.is_some() {
            Class::B2b
        } else if inter_state && orig_total > limit {
            Class::B2cl
        } else {
            Class::B2cs
        };
        let mut ls = conn.prepare(
            "SELECT COALESCE(NULLIF(l.hsn_sac_snapshot, ''), it.hsn_sac, ''), l.name_snapshot, l.qty, l.gst_rate_bp,
                    l.taxable_paise, l.igst_paise, l.cgst_paise, l.sgst_paise, COALESCE(l.hsn_sac_snapshot, '') = ''
             FROM invoice_lines l LEFT JOIN items it ON it.id = l.item_id
             WHERE l.invoice_id = ?1 ORDER BY l.line_no",
        )?;
        let lines = ls
            .query_map([id], |r| {
                Ok(DocLine {
                    hsn: r.get(0)?,
                    name: r.get(1)?,
                    qty: r.get(2)?,
                    rate_bp: r.get(3)?,
                    tot: Tot {
                        taxable_paise: r.get(4)?,
                        igst_paise: r.get(5)?,
                        cgst_paise: r.get(6)?,
                        sgst_paise: r.get(7)?,
                    },
                    hsn_from_catalog: r.get(8)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        out.push(Doc {
            id,
            number,
            series,
            fy,
            date,
            total,
            inter_state,
            pos: pos.unwrap_or_else(|| home.to_string()),
            buyer_gstin: bg,
            buyer_name: bn,
            credit,
            class,
            lines,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------- GSTR-1

fn amt(p: i64) -> Value {
    json!(p as f64 / 100.0)
}

fn rt(bp: i64) -> Value {
    json!(bp as f64 / 100.0)
}

/// Taxable lines grouped by rate: the `itms` of an invoice or note.
fn itms(d: &Doc) -> Vec<Value> {
    let mut by_rate: BTreeMap<i64, Tot> = BTreeMap::new();
    for l in d.lines.iter().filter(|l| l.rate_bp > 0) {
        by_rate.entry(l.rate_bp).or_default().add(&l.tot, 1);
    }
    by_rate
        .into_iter()
        .enumerate()
        .map(|(i, (rate, t))| {
            let mut det = json!({"rt": rt(rate), "txval": amt(t.taxable_paise), "csamt": 0});
            if d.inter_state {
                det["iamt"] = amt(t.igst_paise);
            } else {
                det["camt"] = amt(t.cgst_paise);
                det["samt"] = amt(t.sgst_paise);
            }
            json!({"num": i + 1, "itm_det": det})
        })
        .collect()
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionTotal {
    pub section: String,
    pub count: i64,
    pub tot: Tot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gstr1 {
    pub gstin: String,
    pub fp: String,
    pub json: Value,
    pub sections: Vec<SectionTotal>,
    /// Net of everything reported (invoices minus credit notes), to check
    /// against the sales register.
    pub net: Tot,
}

#[derive(Default)]
struct HsnAcc {
    desc: String,
    qty: i64,
    tot: Tot,
}

fn build_gstr1(conn: &Connection, p: &Period) -> AppResult<(Gstr1, Vec<Doc>)> {
    let biz = billing::business_raw(conn)?;
    let reg = period_registration(conn, p)?;
    let gstin = reg.gstin.clone().expect("regular has a GSTIN");
    let docs = load_docs(conn, p, &gstin, &biz.state_code)?;

    let mut b2b: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut b2cl: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut b2cs: BTreeMap<(String, i64, bool), Tot> = BTreeMap::new();
    let mut cdnr: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut cdnur: Vec<Value> = Vec::new();
    // (inter_state, b2b) -> (nil, exempt)
    let mut nil: BTreeMap<(bool, bool), (i64, i64)> = BTreeMap::new();
    let mut hsn: [BTreeMap<(String, i64), HsnAcc>; 2] = Default::default();
    let mut sec: BTreeMap<&'static str, SectionTotal> = BTreeMap::new();
    let mut net = Tot::default();

    for d in &docs {
        let sign = if d.credit { -1 } else { 1 };
        let taxable_lines: Vec<&DocLine> = d.lines.iter().filter(|l| l.rate_bp > 0).collect();
        let mut doc_tot = Tot::default();
        for l in &taxable_lines {
            doc_tot.add(&l.tot, 1);
        }
        let section = match (d.credit, d.class) {
            (false, Class::B2b) => "b2b",
            (false, Class::B2cl) => "b2cl",
            (false, Class::B2cs) => "b2cs",
            (true, Class::B2b) => "cdnr",
            (true, Class::B2cl) => "cdnur",
            (true, Class::B2cs) => "b2cs",
        };
        if !taxable_lines.is_empty() {
            let e = sec.entry(section).or_insert_with(|| SectionTotal {
                section: section.into(),
                ..Default::default()
            });
            e.count += 1;
            e.tot
                .add(&doc_tot, if section == "b2cs" { sign } else { 1 });
            net.add(&doc_tot, sign);
            match section {
                "b2b" => b2b
                    .entry(d.buyer_gstin.clone().expect("b2b"))
                    .or_default()
                    .push(json!({
                        "inum": d.number, "idt": gst_date(&d.date), "val": amt(d.total), "pos": d.pos,
                        "rchrg": "N", "inv_typ": "R", "itms": itms(d),
                    })),
                "b2cl" => b2cl.entry(d.pos.clone()).or_default().push(json!({
                    "inum": d.number, "idt": gst_date(&d.date), "val": amt(d.total), "itms": itms(d),
                })),
                "cdnr" => cdnr
                    .entry(d.buyer_gstin.clone().expect("cdnr"))
                    .or_default()
                    .push(json!({
                        "nt_num": d.number, "nt_dt": gst_date(&d.date), "ntty": "C", "pos": d.pos,
                        "rchrg": "N", "inv_typ": "R", "val": amt(d.total), "itms": itms(d),
                    })),
                "cdnur" => cdnur.push(json!({
                    "typ": "B2CL", "ntty": "C", "nt_num": d.number, "nt_dt": gst_date(&d.date),
                    "val": amt(d.total), "pos": d.pos, "itms": itms(d),
                })),
                _ => {
                    for l in &taxable_lines {
                        b2cs.entry((d.pos.clone(), l.rate_bp, d.inter_state))
                            .or_default()
                            .add(&l.tot, sign);
                    }
                }
            }
        }
        for l in d.lines.iter().filter(|l| l.rate_bp == 0) {
            let e = nil
                .entry((d.inter_state, d.class == Class::B2b))
                .or_default();
            // Services at 0% are exempt (e.g. health care); goods at 0% are nil-rated.
            if gst::is_sac(&l.hsn) {
                e.1 += sign * l.tot.taxable_paise;
            } else {
                e.0 += sign * l.tot.taxable_paise;
            }
            let s = sec.entry("nil").or_insert_with(|| SectionTotal {
                section: "nil".into(),
                ..Default::default()
            });
            s.tot.add(&l.tot, sign);
            net.add(&l.tot, sign);
        }
        for l in &d.lines {
            let h = &mut hsn[usize::from(d.class != Class::B2b)];
            let e = h.entry((l.hsn.clone(), l.rate_bp)).or_default();
            if e.desc.is_empty() {
                e.desc = l.name.chars().take(30).collect();
            }
            e.qty += sign * l.qty;
            e.tot.add(&l.tot, sign);
        }
    }
    for (k, s) in sec.iter_mut() {
        if *k == "nil" {
            s.count = nil.len() as i64;
        }
    }

    let hsn_json = |m: &BTreeMap<(String, i64), HsnAcc>| -> Vec<Value> {
        m.iter()
            .enumerate()
            .map(|(i, ((code, rate), a))| {
                let sac = gst::is_sac(code);
                json!({
                    "num": i + 1, "hsn_sc": code, "desc": a.desc,
                    "uqc": if sac { "NA" } else { "NOS" }, "qty": if sac { 0 } else { a.qty },
                    "rt": rt(*rate), "txval": amt(a.tot.taxable_paise), "iamt": amt(a.tot.igst_paise),
                    "camt": amt(a.tot.cgst_paise), "samt": amt(a.tot.sgst_paise), "csamt": 0,
                })
            })
            .collect()
    };

    // Table 13: documents issued, per series and financial year.
    let mut series: BTreeMap<(bool, String, String), Vec<&Doc>> = BTreeMap::new();
    for d in &docs {
        series
            .entry((d.credit, d.series.clone(), d.fy.clone()))
            .or_default()
            .push(d);
    }
    let mut inv_docs = Vec::new();
    let mut cn_docs = Vec::new();
    for ((credit, _, _), ds) in &series {
        let list = if *credit { &mut cn_docs } else { &mut inv_docs };
        let first = ds.iter().min_by_key(|d| d.id).expect("non-empty");
        let last = ds.iter().max_by_key(|d| d.id).expect("non-empty");
        list.push(json!({
            "num": list.len() + 1, "from": first.number, "to": last.number,
            "totnum": ds.len(), "cancel": 0, "net_issue": ds.len(),
        }));
    }
    let mut doc_det = Vec::new();
    if !inv_docs.is_empty() {
        doc_det.push(json!({"doc_num": 1, "docs": inv_docs}));
    }
    if !cn_docs.is_empty() {
        doc_det.push(json!({"doc_num": 5, "docs": cn_docs}));
    }

    let mut j = json!({
        "gstin": gstin,
        "fp": p.fp(),
        "version": gst::config().gstr1_json_version,
        "hash": "hash",
        "hsn": {"hsn_b2b": hsn_json(&hsn[0]), "hsn_b2c": hsn_json(&hsn[1])},
        "doc_issue": {"doc_det": doc_det},
    });
    if !b2b.is_empty() {
        j["b2b"] = b2b
            .into_iter()
            .map(|(ctin, inv)| json!({"ctin": ctin, "inv": inv}))
            .collect();
    }
    if !b2cl.is_empty() {
        j["b2cl"] = b2cl
            .into_iter()
            .map(|(pos, inv)| json!({"pos": pos, "inv": inv}))
            .collect();
    }
    if !b2cs.is_empty() {
        j["b2cs"] = b2cs
            .into_iter()
            .map(|((pos, rate, inter), t)| {
                let mut v = json!({
                    "sply_ty": if inter { "INTER" } else { "INTRA" }, "pos": pos, "typ": "OE",
                    "rt": rt(rate), "txval": amt(t.taxable_paise), "csamt": 0,
                });
                if inter {
                    v["iamt"] = amt(t.igst_paise);
                } else {
                    v["camt"] = amt(t.cgst_paise);
                    v["samt"] = amt(t.sgst_paise);
                }
                v
            })
            .collect();
    }
    if !cdnr.is_empty() {
        j["cdnr"] = cdnr
            .into_iter()
            .map(|(ctin, nt)| json!({"ctin": ctin, "nt": nt}))
            .collect();
    }
    if !cdnur.is_empty() {
        j["cdnur"] = Value::Array(cdnur);
    }
    if !nil.is_empty() {
        j["nil"] = json!({"inv": nil.iter().map(|((inter, b2b), (n, e))| json!({
            "sply_ty": match (inter, b2b) {
                (true, true) => "INTRB2B", (false, true) => "INTRAB2B",
                (true, false) => "INTRB2C", (false, false) => "INTRAB2C",
            },
            "nil_amt": amt(*n), "expt_amt": amt(*e), "ngsup_amt": 0,
        })).collect::<Vec<_>>()});
    }
    Ok((
        Gstr1 {
            gstin,
            fp: p.fp(),
            json: j,
            sections: sec.into_values().collect(),
            net,
        },
        docs,
    ))
}

// ---------------------------------------------------------------- GSTR-1 Excel

fn pos_label(code: &str) -> String {
    gst::state(code).map_or(code.to_string(), |s| format!("{code}-{}", s.name))
}

fn excel_date(iso: &str) -> String {
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let d = Ymd::parse(iso).expect("valid");
    format!("{:02}-{}-{}", d.d, M[d.m as usize - 1], d.y)
}

fn t(s: impl Into<String>) -> Cell {
    Cell::Text(s.into())
}

/// The GSTR-1 workbook in the offline tool's sheet layout.
fn gstr1_sheets(g: &Gstr1, docs: &[Doc], p: &Period) -> Vec<(&'static str, Table)> {
    use ColKind::{Money, Rate, Text};
    let mk = |title: &str, cols: &[(&str, ColKind)], rows: Vec<Vec<Cell>>| {
        finish(
            title,
            p.from,
            p.to,
            cols.iter().map(|(l, k)| col(l, *k)).collect(),
            rows,
            false,
        )
    };
    let rate_rows = |d: &Doc| -> Vec<(i64, Tot)> {
        let mut m: BTreeMap<i64, Tot> = BTreeMap::new();
        for l in d.lines.iter().filter(|l| l.rate_bp > 0) {
            m.entry(l.rate_bp).or_default().add(&l.tot, 1);
        }
        m.into_iter().collect()
    };
    let mut b2b = Vec::new();
    let mut b2cl = Vec::new();
    let mut cdnr = Vec::new();
    let mut cdnur = Vec::new();
    for d in docs {
        for (rate, tot) in rate_rows(d) {
            match (d.credit, d.class) {
                (false, Class::B2b) => b2b.push(vec![
                    t(d.buyer_gstin.clone().unwrap_or_default()),
                    t(d.buyer_name.clone().unwrap_or_default()),
                    t(&d.number),
                    t(excel_date(&d.date)),
                    Cell::Int(d.total),
                    t(pos_label(&d.pos)),
                    t("N"),
                    t(""),
                    t("Regular B2B"),
                    t(""),
                    Cell::Int(rate),
                    Cell::Int(tot.taxable_paise),
                    Cell::Int(0),
                ]),
                (false, Class::B2cl) => b2cl.push(vec![
                    t(&d.number),
                    t(excel_date(&d.date)),
                    Cell::Int(d.total),
                    t(pos_label(&d.pos)),
                    t(""),
                    Cell::Int(rate),
                    Cell::Int(tot.taxable_paise),
                    Cell::Int(0),
                    t(""),
                ]),
                (true, Class::B2b) => cdnr.push(vec![
                    t(d.buyer_gstin.clone().unwrap_or_default()),
                    t(d.buyer_name.clone().unwrap_or_default()),
                    t(&d.number),
                    t(excel_date(&d.date)),
                    t("C"),
                    t(pos_label(&d.pos)),
                    t("N"),
                    t("Regular B2B"),
                    Cell::Int(d.total),
                    t(""),
                    Cell::Int(rate),
                    Cell::Int(tot.taxable_paise),
                    Cell::Int(0),
                ]),
                (true, Class::B2cl) => cdnur.push(vec![
                    t("B2CL"),
                    t(&d.number),
                    t(excel_date(&d.date)),
                    t("C"),
                    t(pos_label(&d.pos)),
                    Cell::Int(d.total),
                    t(""),
                    Cell::Int(rate),
                    Cell::Int(tot.taxable_paise),
                    Cell::Int(0),
                ]),
                _ => {}
            }
        }
    }
    let b2cs_rows: Vec<Vec<Cell>> = g.json["b2cs"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| {
                    vec![
                        t("OE"),
                        t(pos_label(v["pos"].as_str().unwrap_or(""))),
                        t(""),
                        Cell::Int((v["rt"].as_f64().unwrap_or(0.0) * 100.0).round() as i64),
                        Cell::Int((v["txval"].as_f64().unwrap_or(0.0) * 100.0).round() as i64),
                        Cell::Int(0),
                        t(""),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    let exemp_rows: Vec<Vec<Cell>> = g.json["nil"]["inv"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| {
                    let desc = match v["sply_ty"].as_str().unwrap_or("") {
                        "INTRB2B" => "Inter-State supplies to registered persons",
                        "INTRAB2B" => "Intra-State supplies to registered persons",
                        "INTRB2C" => "Inter-State supplies to unregistered persons",
                        _ => "Intra-State supplies to unregistered persons",
                    };
                    vec![
                        t(desc),
                        Cell::Int((v["nil_amt"].as_f64().unwrap_or(0.0) * 100.0).round() as i64),
                        Cell::Int((v["expt_amt"].as_f64().unwrap_or(0.0) * 100.0).round() as i64),
                        Cell::Int(0),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    let hsn_rows = |key: &str| -> Vec<Vec<Cell>> {
        g.json["hsn"][key]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|v| {
                        let p = |k: &str| (v[k].as_f64().unwrap_or(0.0) * 100.0).round() as i64;
                        let val = p("txval") + p("iamt") + p("camt") + p("samt");
                        vec![
                            t(v["hsn_sc"].as_str().unwrap_or("")),
                            t(v["desc"].as_str().unwrap_or("")),
                            t(if v["uqc"] == "NA" {
                                "NA"
                            } else {
                                "NOS-NUMBERS"
                            }),
                            Cell::Int(v["qty"].as_i64().unwrap_or(0)),
                            Cell::Int(val),
                            Cell::Int(p("rt")),
                            Cell::Int(p("txval")),
                            Cell::Int(p("iamt")),
                            Cell::Int(p("camt")),
                            Cell::Int(p("samt")),
                            Cell::Int(0),
                        ]
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let doc_rows: Vec<Vec<Cell>> = g.json["doc_issue"]["doc_det"]
        .as_array()
        .map(|a| {
            a.iter()
                .flat_map(|d| {
                    let nature = if d["doc_num"] == 5 {
                        "Credit Note"
                    } else {
                        "Invoices for outward supply"
                    };
                    d["docs"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(move |x| {
                            vec![
                                t(nature),
                                t(x["from"].as_str().unwrap_or("")),
                                t(x["to"].as_str().unwrap_or("")),
                                Cell::Int(x["totnum"].as_i64().unwrap_or(0)),
                                Cell::Int(x["cancel"].as_i64().unwrap_or(0)),
                            ]
                        })
                })
                .collect()
        })
        .unwrap_or_default();
    use ColKind::Int;
    let hsn_cols: &[(&str, ColKind)] = &[
        ("HSN", Text),
        ("Description", Text),
        ("UQC", Text),
        ("Total Quantity", Int),
        ("Total Value", Money),
        ("Rate", Rate),
        ("Taxable Value", Money),
        ("Integrated Tax Amount", Money),
        ("Central Tax Amount", Money),
        ("State/UT Tax Amount", Money),
        ("Cess Amount", Money),
    ];
    vec![
        (
            "b2b",
            mk(
                "b2b",
                &[
                    ("GSTIN/UIN of Recipient", Text),
                    ("Receiver Name", Text),
                    ("Invoice Number", Text),
                    ("Invoice date", Text),
                    ("Invoice Value", Money),
                    ("Place Of Supply", Text),
                    ("Reverse Charge", Text),
                    ("Applicable % of Tax Rate", Text),
                    ("Invoice Type", Text),
                    ("E-Commerce GSTIN", Text),
                    ("Rate", Rate),
                    ("Taxable Value", Money),
                    ("Cess Amount", Money),
                ],
                b2b,
            ),
        ),
        (
            "b2cl",
            mk(
                "b2cl",
                &[
                    ("Invoice Number", Text),
                    ("Invoice date", Text),
                    ("Invoice Value", Money),
                    ("Place Of Supply", Text),
                    ("Applicable % of Tax Rate", Text),
                    ("Rate", Rate),
                    ("Taxable Value", Money),
                    ("Cess Amount", Money),
                    ("E-Commerce GSTIN", Text),
                ],
                b2cl,
            ),
        ),
        (
            "b2cs",
            mk(
                "b2cs",
                &[
                    ("Type", Text),
                    ("Place Of Supply", Text),
                    ("Applicable % of Tax Rate", Text),
                    ("Rate", Rate),
                    ("Taxable Value", Money),
                    ("Cess Amount", Money),
                    ("E-Commerce GSTIN", Text),
                ],
                b2cs_rows,
            ),
        ),
        (
            "cdnr",
            mk(
                "cdnr",
                &[
                    ("GSTIN/UIN of Recipient", Text),
                    ("Receiver Name", Text),
                    ("Note Number", Text),
                    ("Note Date", Text),
                    ("Note Type", Text),
                    ("Place Of Supply", Text),
                    ("Reverse Charge", Text),
                    ("Note Supply Type", Text),
                    ("Note Value", Money),
                    ("Applicable % of Tax Rate", Text),
                    ("Rate", Rate),
                    ("Taxable Value", Money),
                    ("Cess Amount", Money),
                ],
                cdnr,
            ),
        ),
        (
            "cdnur",
            mk(
                "cdnur",
                &[
                    ("UR Type", Text),
                    ("Note Number", Text),
                    ("Note Date", Text),
                    ("Note Type", Text),
                    ("Place Of Supply", Text),
                    ("Note Value", Money),
                    ("Applicable % of Tax Rate", Text),
                    ("Rate", Rate),
                    ("Taxable Value", Money),
                    ("Cess Amount", Money),
                ],
                cdnur,
            ),
        ),
        (
            "exemp",
            mk(
                "exemp",
                &[
                    ("Description", Text),
                    ("Nil Rated Supplies", Money),
                    ("Exempted(other than nil rated/non GST supply)", Money),
                    ("Non-GST Supplies", Money),
                ],
                exemp_rows,
            ),
        ),
        ("hsn(b2b)", mk("hsn(b2b)", hsn_cols, hsn_rows("hsn_b2b"))),
        ("hsn(b2c)", mk("hsn(b2c)", hsn_cols, hsn_rows("hsn_b2c"))),
        (
            "docs",
            mk(
                "docs",
                &[
                    ("Nature of Document", Text),
                    ("Sr. No. From", Text),
                    ("Sr. No. To", Text),
                    ("Total Number", Int),
                    ("Cancelled", Int),
                ],
                doc_rows,
            ),
        ),
    ]
}

// ---------------------------------------------------------------- registers and 3B

/// Every bill and credit note in the period (all types), credit notes
/// negative. This is the number everything else must add up to.
fn sales_register(conn: &Connection, p: &Period, credit_only: bool) -> AppResult<Table> {
    use ColKind::{Money, Text};
    let mut st = conn.prepare(
        "SELECT i.business_date, i.number, i.doc_type, (SELECT number FROM invoices o WHERE o.id = i.cancels_invoice_id),
                COALESCE(g.buyer_gstin, ''), COALESCE(g.buyer_name, c.name, ''), COALESCE(g.pos_code, ''),
                i.taxable_paise, i.cgst_paise, i.sgst_paise, i.igst_paise, i.roundoff_paise, i.total_paise, i.status
         FROM invoices i LEFT JOIN invoice_gst g ON g.invoice_id = i.id LEFT JOIN customers c ON c.id = i.customer_id
         WHERE i.business_date BETWEEN ?1 AND ?2 AND (?3 = 0 OR i.doc_type = 'credit_note') ORDER BY i.id",
    )?;
    let rows = st
        .query_map(params![p.from.iso(), p.to.iso(), credit_only as i64], |r| {
            let doc: String = r.get(2)?;
            let s = if doc == "credit_note" { -1 } else { 1 };
            let pos: String = r.get(6)?;
            Ok(vec![
                t(r.get::<_, String>(0)?
                    .split('-')
                    .rev()
                    .collect::<Vec<_>>()
                    .join("/")),
                t(r.get::<_, String>(1)?),
                t(match doc.as_str() {
                    "tax_invoice" => "Tax invoice",
                    "bill_of_supply" => "Bill of supply",
                    _ => "Credit note",
                }),
                t(r.get::<_, Option<String>>(3)?.unwrap_or_default()),
                t(r.get::<_, String>(4)?),
                t(r.get::<_, String>(5)?),
                t(if pos.is_empty() {
                    String::new()
                } else {
                    pos_label(&pos)
                }),
                Cell::Int(s * r.get::<_, i64>(7)?),
                Cell::Int(s * r.get::<_, i64>(8)?),
                Cell::Int(s * r.get::<_, i64>(9)?),
                Cell::Int(s * r.get::<_, i64>(10)?),
                Cell::Int(s * r.get::<_, i64>(11)?),
                Cell::Int(s * r.get::<_, i64>(12)?),
                t(if r.get::<_, String>(13)? == "cancelled" {
                    "Cancelled (credit note issued)"
                } else {
                    ""
                }),
            ])
        })?
        .collect::<Result<_, _>>()?;
    Ok(finish(
        if credit_only {
            "Credit note register"
        } else {
            "Sales register"
        },
        p.from,
        p.to,
        vec![
            col("Date", Text),
            col("Number", Text),
            col("Type", Text),
            col("Against bill", Text),
            col("Customer GSTIN", Text),
            col("Customer", Text),
            col("Place of supply", Text),
            col("Taxable value", Money),
            col("CGST", Money),
            col("SGST", Money),
            col("IGST", Money),
            col("Round off", Money),
            col("Total", Money),
            col("Note", Text),
        ],
        rows,
        true,
    ))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateRow {
    pub pos_code: String,
    pub pos_name: String,
    pub taxable_paise: i64,
    pub igst_paise: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gstr3b {
    /// 3.1(a) Outward taxable supplies (other than zero rated, nil rated and exempted).
    pub outward_taxable: Tot,
    /// 3.1(c) Nil rated and exempted supplies.
    pub nil_exempt_paise: i64,
    /// 3.2 Inter-state supplies to unregistered persons, by place of supply.
    pub interstate_unregistered: Vec<StateRow>,
}

fn build_3b(g: &Gstr1, docs: &[Doc]) -> Gstr3b {
    let nil = g
        .sections
        .iter()
        .find(|s| s.section == "nil")
        .map_or(0, |s| s.tot.taxable_paise);
    let mut outward = g.net;
    outward.taxable_paise -= nil;
    let mut by_state: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for d in docs
        .iter()
        .filter(|d| d.class != Class::B2b && d.inter_state)
    {
        let s = if d.credit { -1 } else { 1 };
        let e = by_state.entry(d.pos.clone()).or_default();
        for l in d.lines.iter().filter(|l| l.rate_bp > 0) {
            e.0 += s * l.tot.taxable_paise;
            e.1 += s * l.tot.igst_paise;
        }
    }
    Gstr3b {
        outward_taxable: outward,
        nil_exempt_paise: nil,
        interstate_unregistered: by_state
            .into_iter()
            .map(|(c, (tx, ig))| StateRow {
                pos_name: gst::state(&c).map_or(String::new(), |s| s.name.to_string()),
                pos_code: c,
                taxable_paise: tx,
                igst_paise: ig,
            })
            .collect(),
    }
}

fn table_3b(b: &Gstr3b, p: &Period) -> Table {
    use ColKind::{Money, Text};
    let mut rows = vec![
        vec![
            t("3.1(a) Outward taxable supplies"),
            Cell::Int(b.outward_taxable.taxable_paise),
            Cell::Int(b.outward_taxable.igst_paise),
            Cell::Int(b.outward_taxable.cgst_paise),
            Cell::Int(b.outward_taxable.sgst_paise),
        ],
        vec![
            t("3.1(c) Nil rated and exempted supplies"),
            Cell::Int(b.nil_exempt_paise),
            Cell::Int(0),
            Cell::Int(0),
            Cell::Int(0),
        ],
    ];
    for s in &b.interstate_unregistered {
        rows.push(vec![
            t(format!(
                "3.2 Unregistered persons — {}",
                pos_label(&s.pos_code)
            )),
            Cell::Int(s.taxable_paise),
            Cell::Int(s.igst_paise),
            Cell::Int(0),
            Cell::Int(0),
        ]);
    }
    finish(
        "GSTR-3B helper",
        p.from,
        p.to,
        vec![
            col("Table", Text),
            col("Taxable value", Money),
            col("IGST", Money),
            col("CGST", Money),
            col("SGST", Money),
        ],
        rows,
        false,
    )
}

/// Composition: turnover for the quarterly statement (CMP-08) and annual
/// return — bills of supply minus credit notes against them.
fn composition_turnover(conn: &Connection, p: &Period) -> AppResult<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN i.doc_type = 'credit_note' THEN -i.total_paise ELSE i.total_paise END), 0)
         FROM invoices i JOIN invoice_gst g ON g.invoice_id = i.id
         JOIN tax_registrations r ON r.id = g.registration_id
         WHERE i.business_date BETWEEN ?1 AND ?2 AND r.status = 'composition'",
        params![p.from.iso(), p.to.iso()],
        |r| r.get(0),
    )?)
}

// ---------------------------------------------------------------- checks

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// "error" blocks the export; "warning" doesn't.
    pub level: String,
    pub kind: String,
    pub message: String,
}

fn issue(level: &str, kind: &str, message: impl Into<String>) -> Issue {
    Issue {
        level: level.into(),
        kind: kind.into(),
        message: message.into(),
    }
}

/// Hash of the bills in a period (ids and their chain hashes). Bills are
/// immutable, so this only changes if the database was tampered with or a
/// bill was somehow added later.
fn period_hash(conn: &Connection, from: &str, to: &str) -> AppResult<(String, i64)> {
    let mut st = conn.prepare(
        "SELECT id, hash FROM invoices WHERE business_date BETWEEN ?1 AND ?2 ORDER BY id",
    )?;
    let mut h = Sha256::new();
    let mut n = 0;
    for row in st.query_map(params![from, to], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })? {
        let (id, hash) = row?;
        h.update(id.to_be_bytes());
        h.update(hash.as_bytes());
        n += 1;
    }
    Ok((hex::encode(h.finalize()), n))
}

fn check(conn: &Connection, p: &Period, docs: &[Doc], g: &Gstr1) -> AppResult<Vec<Issue>> {
    let mut out = Vec::new();
    let home = billing::business_raw(conn)?.state_code;
    let min = tax::hsn_min_digits(&tax::tax_settings(conn)?);
    let mut seen = std::collections::HashSet::new();
    for d in docs.iter().filter(|d| !d.credit) {
        for l in &d.lines {
            match (gst::check_hsn(&l.hsn, min), l.hsn_from_catalog) {
                (Err(e), _) if seen.insert(("e", l.name.clone())) => {
                    out.push(issue(
                        "error",
                        "hsn",
                        format!(
                            "{}: {e}. Add it in Catalog (edit the item → HSN/SAC), then come back here. (First seen on bill {}.)",
                            l.name, d.number
                        ),
                    ));
                }
                (Ok(()), true) if seen.insert(("w", l.name.clone())) => {
                    out.push(issue(
                        "warning",
                        "hsn",
                        format!(
                            "{} was billed without an HSN/SAC code (e.g. bill {}). The HSN summary uses its current code {}.",
                            l.name, d.number, l.hsn
                        ),
                    ));
                }
                _ => {}
            }
        }
        if let Some(b) = &d.buyer_gstin
            && gst::validate_gstin(b).is_err()
        {
            out.push(issue(
                "error",
                "gstin",
                format!("Bill {}: the customer GSTIN {b} isn't valid.", d.number),
            ));
        }
        if d.inter_state != (d.pos != home) {
            out.push(issue(
                "error",
                "pos",
                format!(
                    "Bill {}: the tax type doesn't match the place of supply.",
                    d.number
                ),
            ));
        }
    }
    for gap in billing::numbering_gaps(conn)? {
        if docs
            .iter()
            .any(|d| d.series == gap.series && d.fy == gap.fy)
        {
            out.push(issue(
                "error",
                "gap",
                format!(
                    "Bill numbers {}/{} have a gap (missing {:?}).",
                    gap.series, gap.fy, gap.missing
                ),
            ));
        }
    }
    let chain = billing::verify_invoice_chain(conn)?;
    if !chain.ok {
        out.push(issue(
            "error",
            "chain",
            "Bills don't match their saved fingerprints. The data may have been changed outside Revisit.",
        ));
    }
    if g.json["b2cs"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v["txval"].as_f64().unwrap_or(0.0) < 0.0))
    {
        out.push(issue(
            "warning",
            "negative",
            "Credit notes are larger than sales for one rate or state (B2C small). Check with your accountant before uploading.",
        ));
    }
    // The latest export of each overlapping period: if its bills have
    // changed since, the file on disk is out of date.
    let mut latest: BTreeMap<(String, String), (String, String)> = BTreeMap::new();
    for (when, from, to, hash) in past_exports(conn, p)? {
        latest.insert((from, to), (when, hash));
    }
    for ((from, to), (when, hash)) in latest {
        let (now, _) = period_hash(conn, &from, &to)?;
        if now != hash {
            if is_filed(conn, &from, &to)? {
                out.push(issue(
                    "error",
                    "changed",
                    format!("Bills of a filed period changed after they were exported on {when}. This shouldn't be possible — contact support before filing anything."),
                ));
            } else {
                out.push(issue(
                    "warning",
                    "changed",
                    format!("Bills were added or changed after your export on {when}. Export again and use the new file."),
                ));
            }
        }
    }
    Ok(out)
}

fn past_exports(conn: &Connection, p: &Period) -> AppResult<Vec<(String, String, String, String)>> {
    let mut st = conn.prepare(
        "SELECT created_at, from_date, to_date, data_hash FROM gst_exports
         WHERE from_date <= ?2 AND to_date >= ?1 ORDER BY id",
    )?;
    let v = st
        .query_map(params![p.from.iso(), p.to.iso()], |r| {
            let at: i64 = r.get(0)?;
            let d = dates::ist_date(at);
            Ok((
                format!("{:02}/{:02}/{}", d.d, d.m, d.y),
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

// ---------------------------------------------------------------- API

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GstSummary {
    pub from: String,
    pub to: String,
    pub status: GstStatus,
    pub gstin: Option<String>,
    pub sections: Vec<SectionTotal>,
    pub gstr3b: Option<Gstr3b>,
    pub register_net: Tot,
    pub composition_turnover_paise: Option<i64>,
    pub issues: Vec<Issue>,
    pub filed: bool,
    pub can_file: bool,
    pub filings: Vec<Filing>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Filing {
    pub from: String,
    pub to: String,
    pub filed_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GstExport {
    Gstr1Json,
    Gstr1Xlsx,
    Gstr3b,
    Registers,
    Pack,
}

fn register_net(conn: &Connection, p: &Period) -> AppResult<Tot> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(s * taxable_paise), 0), COALESCE(SUM(s * igst_paise), 0),
                COALESCE(SUM(s * cgst_paise), 0), COALESCE(SUM(s * sgst_paise), 0)
         FROM (SELECT CASE WHEN doc_type = 'credit_note' THEN -1 ELSE 1 END AS s, * FROM invoices
               WHERE business_date BETWEEN ?1 AND ?2)",
        params![p.from.iso(), p.to.iso()],
        |r| {
            Ok(Tot {
                taxable_paise: r.get(0)?,
                igst_paise: r.get(1)?,
                cgst_paise: r.get(2)?,
                sgst_paise: r.get(3)?,
            })
        },
    )?)
}

fn filings(conn: &Connection) -> AppResult<Vec<Filing>> {
    let mut st = conn
        .prepare("SELECT from_date, to_date, filed_at FROM gst_filings ORDER BY from_date DESC")?;
    let v = st
        .query_map([], |r| {
            Ok(Filing {
                from: r.get(0)?,
                to: r.get(1)?,
                filed_at: r.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

fn is_filed(conn: &Connection, from: &str, to: &str) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM gst_filings WHERE from_date <= ?2 AND to_date >= ?1",
            params![from, to],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Is `date` inside a period marked as filed?
pub fn date_is_filed(conn: &Connection, date: &str) -> AppResult<bool> {
    is_filed(conn, date, date)
}

impl Core {
    /// What the GST screen shows for a period: section totals, the 3B
    /// helper, and everything to fix before exporting.
    pub fn gst_summary(&self, from: &str, to: &str) -> AppResult<GstSummary> {
        self.require(Permission::ViewReports)?;
        let p = period(from, to)?;
        let conn = self.conn();
        let reg = tax::registration_on(&conn, &p.to.iso())?;
        let today = dates::ist_date(now_unix());
        let filed = is_filed(&conn, &p.from.iso(), &p.to.iso())?;
        let register_net = register_net(&conn, &p)?;
        let mut s = GstSummary {
            from: p.from.iso(),
            to: p.to.iso(),
            status: reg.status,
            gstin: reg.gstin.clone(),
            sections: vec![],
            gstr3b: None,
            register_net,
            composition_turnover_paise: None,
            issues: vec![],
            filed,
            can_file: !filed && p.to < today,
            filings: filings(&conn)?,
        };
        if period_registration(&conn, &p).is_ok() {
            let (g, docs) = build_gstr1(&conn, &p)?;
            s.issues = check(&conn, &p, &docs, &g)?;
            s.gstr3b = Some(build_3b(&g, &docs));
            s.sections = g.sections;
        }
        if reg.status == GstStatus::Composition
            || tax::registrations(&conn)?
                .iter()
                .any(|r| r.status == GstStatus::Composition && r.effective_from <= p.to.iso())
        {
            s.composition_turnover_paise = Some(composition_turnover(&conn, &p)?);
        }
        Ok(s)
    }

    /// Make a GST file for the period. Owner only (fresh PIN); refused while
    /// there are errors to fix; recorded with a hash of the bills covered.
    pub fn gst_export(
        &self,
        kind: GstExport,
        from: &str,
        to: &str,
        password: Option<&str>,
    ) -> AppResult<ExportFile> {
        let me = self.require(Permission::ManageTax)?;
        let p = period(from, to)?;
        let conn = self.conn();
        let (g, docs) = build_gstr1(&conn, &p)?;
        let issues = check(&conn, &p, &docs, &g)?;
        if let Some(e) = issues.iter().find(|i| i.level == "error") {
            return Err(AppError::Validation(format!(
                "Fix this before exporting: {}",
                e.message
            )));
        }
        let label = p.label();
        let pretty = |v: &Value| serde_json::to_vec(v).expect("json");
        let gstr1_xlsx = || {
            let sheets = gstr1_sheets(&g, &docs, &p);
            let refs: Vec<(&str, &Table)> = sheets.iter().map(|(n, t)| (*n, t)).collect();
            reports::to_xlsx_sheets(&refs, false)
        };
        let b3 = build_3b(&g, &docs);
        let (file_name, bytes, record) = match kind {
            GstExport::Gstr1Json => (
                format!("GSTR1-{}-{}.json", g.gstin, p.fp()),
                pretty(&g.json),
                "gstr1",
            ),
            GstExport::Gstr1Xlsx => (
                format!("GSTR1-{}-{}.xlsx", g.gstin, p.fp()),
                gstr1_xlsx()?,
                "gstr1",
            ),
            GstExport::Gstr3b => (
                format!("GSTR3B-helper-{label}.xlsx"),
                reports::to_xlsx(&table_3b(&b3, &p))?,
                "gstr3b",
            ),
            GstExport::Registers => {
                let sr = sales_register(&conn, &p, false)?;
                let cr = sales_register(&conn, &p, true)?;
                (
                    format!("Sales-register-{label}.xlsx"),
                    reports::to_xlsx_sheets(&[("Sales", &sr), ("Credit notes", &cr)], true)?,
                    "registers",
                )
            }
            GstExport::Pack => {
                let sr = sales_register(&conn, &p, false)?;
                let cr = sales_register(&conn, &p, true)?;
                let sheets = gstr1_sheets(&g, &docs, &p);
                let hsn: Vec<(&str, &Table)> = sheets
                    .iter()
                    .filter(|(n, _)| n.starts_with("hsn"))
                    .map(|(n, t)| (*n, t))
                    .collect();
                let files: Vec<(String, Vec<u8>)> = vec![
                    (
                        format!("GSTR1-{}-{}.json", g.gstin, p.fp()),
                        pretty(&g.json),
                    ),
                    (format!("GSTR1-{}-{}.xlsx", g.gstin, p.fp()), gstr1_xlsx()?),
                    (
                        format!("GSTR3B-helper-{label}.xlsx"),
                        reports::to_xlsx(&table_3b(&b3, &p))?,
                    ),
                    (
                        format!("Sales-register-{label}.xlsx"),
                        reports::to_xlsx(&sr)?,
                    ),
                    (
                        format!("Credit-note-register-{label}.xlsx"),
                        reports::to_xlsx(&cr)?,
                    ),
                    (
                        format!("HSN-summary-{label}.xlsx"),
                        reports::to_xlsx_sheets(&hsn, true)?,
                    ),
                    ("README.txt".into(), readme(&g, &p).into_bytes()),
                ];
                (
                    format!("Accountant-pack-{}-{label}.zip", g.gstin),
                    zip(&files, password)?,
                    "pack",
                )
            }
        };
        let (hash, n) = period_hash(&conn, &p.from.iso(), &p.to.iso())?;
        conn.execute(
            "INSERT INTO gst_exports (kind, from_date, to_date, data_hash, invoices, user_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![record, p.from.iso(), p.to.iso(), hash, n, me.user_id, now_unix()],
        )?;
        audit::append(
            &conn,
            Some(me.user_id),
            "gst.exported",
            "gst",
            record,
            json!({"from": p.from.iso(), "to": p.to.iso(), "bills": n, "zip_locked": password.is_some()}),
        )?;
        Ok(ExportFile { file_name, bytes })
    }

    /// Mark a past period as filed. No bill can be dated in it afterwards;
    /// credit notes for its bills go into the current period.
    pub fn gst_mark_filed(&self, from: &str, to: &str) -> AppResult<()> {
        let me = self.require(Permission::ManageTax)?;
        let p = period(from, to)?;
        let today = dates::ist_date(now_unix());
        if p.to >= today {
            return Err(AppError::validation(
                "A period can be marked as filed only after it has ended.",
            ));
        }
        let conn = self.conn();
        if is_filed(&conn, &p.from.iso(), &p.to.iso())? {
            return Err(AppError::validation(
                "This period is already marked as filed.",
            ));
        }
        conn.execute(
            "INSERT INTO gst_filings (from_date, to_date, filed_by, filed_at) VALUES (?1, ?2, ?3, ?4)",
            params![p.from.iso(), p.to.iso(), me.user_id, now_unix()],
        )?;
        audit::append(
            &conn,
            Some(me.user_id),
            "gst.period_filed",
            "gst",
            &p.label(),
            json!({"from": p.from.iso(), "to": p.to.iso()}),
        )?;
        Ok(())
    }
}

fn readme(g: &Gstr1, p: &Period) -> String {
    format!(
        "Revisit accountant pack\r\n\r\nGSTIN: {}\r\nPeriod: {} to {}\r\nReturn period (fp): {}\r\nJSON format: GST offline tool {}\r\n\r\n\
         GSTR1-*.json   upload on the GST portal (Returns > GSTR-1 > Prepare offline > Upload)\r\n\
         GSTR1-*.xlsx   the same data in the offline tool's sheet layout\r\n\
         GSTR3B-helper  figures for tables 3.1 and 3.2 of GSTR-3B\r\n\
         Sales / credit note registers and HSN summary for your records\r\n\r\n\
         Made fresh from the bills in Revisit. Check everything before filing; Revisit does not file returns.\r\n",
        g.gstin,
        p.from.iso(),
        p.to.iso(),
        g.fp,
        gst::config().gstr1_json_version
    )
}

fn zip(files: &[(String, Vec<u8>)], password: Option<&str>) -> AppResult<Vec<u8>> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let err = |_| AppError::Internal("zip".into());
    if let Some(pw) = password
        && (pw.chars().count() < 8 || pw.chars().count() > 64)
    {
        return Err(AppError::validation(
            "Use a password of 8 to 64 characters, or leave it empty.",
        ));
    }
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        let mut o = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        if let Some(pw) = password {
            o = o.with_aes_encryption(zip::AesMode::Aes256, pw);
        }
        w.start_file(name.as_str(), o).map_err(err)?;
        w.write_all(bytes)
            .map_err(|_| AppError::Internal("zip".into()))?;
    }
    Ok(w.finish().map_err(err)?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_are_months_or_quarters() {
        assert!(period("2025-04-01", "2025-04-30").is_ok());
        assert!(period("2025-04-01", "2025-06-30").is_ok());
        assert!(period("2024-02-01", "2024-02-29").is_ok());
        assert!(period("2025-02-01", "2025-02-29").is_err());
        assert!(period("2025-05-01", "2025-07-31").is_err()); // not a GST quarter
        assert!(period("2025-04-02", "2025-04-30").is_err());
        assert!(period("2025-04-01", "2025-05-31").is_err());
        assert_eq!(period("2025-04-01", "2025-06-30").unwrap().fp(), "062025");
        assert!(period("2099-01-01", "2099-01-31").is_err()); // future
    }
}
