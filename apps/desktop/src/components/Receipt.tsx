import { useEffect, useState } from "react";
import { formatPaise, formatRateBp } from "@revisit/core";
import { api, errorMessage, type Receipt } from "../api";
import { t } from "../i18n";

/** Square QR drawn as SVG rectangles from the module grid made in Rust. */
export function QrSvg({ size, modules, px = 3 }: { size: number; modules: boolean[]; px?: number }) {
  const q = 4; // quiet zone
  const dim = (size + q * 2) * px;
  return (
    <svg width={dim} height={dim} viewBox={`0 0 ${size + q * 2} ${size + q * 2}`} role="img" aria-label={t("receipt.upiQr")} shapeRendering="crispEdges">
      <rect width="100%" height="100%" fill="#fff" />
      {modules.map((dark, i) =>
        dark ? <rect key={i} x={(i % size) + q} y={Math.floor(i / size) + q} width={1} height={1} fill="#000" /> : null,
      )}
    </svg>
  );
}

const DOC_TITLE = {
  tax_invoice: "receipt.taxInvoice",
  bill_of_supply: "receipt.billOfSupply",
  credit_note: "receipt.creditNote",
} as const;

/** Printable bill. Width follows the printer paper set in Settings. */
export function ReceiptView({ id }: { id: number }) {
  const [r, setR] = useState<Receipt | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.receipt(id).then(setR, (e) => setError(errorMessage(e)));
  }, [id]);
  if (error) return <p className="err">{error}</p>;
  if (!r) return null;
  const b = r.bill;
  const biz = r.business;
  const gst = biz.gstStatus === "regular";
  return (
    <div className="print-area receipt mx-auto bg-white p-3 font-mono text-[12px] leading-snug text-black shadow" data-paper={r.paperWidthMm === 58 ? "58" : "80"}>
      <div className="text-center">
        {r.logo && <img src={r.logo} alt="" className="mx-auto mb-1 max-h-16" />}
        <div className="text-[14px] font-bold">{biz.name}</div>
        {gst && biz.legalName && biz.legalName !== biz.name && <div>{biz.legalName}</div>}
        <div>{biz.address}</div>
        <div>{t("receipt.phone", { phone: biz.phone })}</div>
        {gst && biz.gstin && <div>GSTIN: {biz.gstin}</div>}
        <div className="mt-1 font-bold">{t(DOC_TITLE[b.docType])}</div>
        {b.status === "cancelled" && <div className="font-bold">{t("receipt.cancelled", { cn: b.cancelledByNumber ?? "" })}</div>}
      </div>
      <hr className="my-1 border-dashed border-black" />
      <div className="flex justify-between"><span>{b.number}</span><span>{b.date.split("-").reverse().join("/")} {b.time}</span></div>
      {b.cancelsNumber && <div>{t("receipt.against", { number: b.cancelsNumber })}</div>}
      {b.cancelReason && <div>{t("receipt.reason", { reason: b.cancelReason })}</div>}
      {b.extras.tableToken && <div className="text-[14px] font-bold">{t("receipt.token", { token: b.extras.tableToken })}</div>}
      {b.customerName && <div>{b.customerName} {b.customerPhone && `(${b.customerPhone.slice(-4).padStart(10, "•")})`}</div>}
      <hr className="my-1 border-dashed border-black" />
      {b.lines.map((l, i) => (
        <div key={i}>
          <div>{l.name}{l.variant ? ` (${l.variant})` : ""}{gst && l.hsnSac ? ` · ${l.hsnSac}` : ""}</div>
          <div className="flex justify-between">
            <span>{l.qty} × {formatPaise(l.unitPricePaise)}{gst && ` · ${formatRateBp(l.gstRateBp)}`}</span>
            <span>{formatPaise(l.grossPaise)}</span>
          </div>
          {l.discountPaise > 0 && <div className="flex justify-between"><span>{t("receipt.discount")}</span><span>-{formatPaise(l.discountPaise)}</span></div>}
          {l.staffName && <div className="text-[11px]">{t("receipt.servedBy", { name: l.staffName })}</div>}
        </div>
      ))}
      <hr className="my-1 border-dashed border-black" />
      <Row label={t("receipt.subtotal")} v={b.subtotalPaise} />
      {b.discountPaise > 0 && <Row label={t("receipt.discountTotal")} v={-b.discountPaise} />}
      {b.loyaltyPaise > 0 && <div className="text-[11px]">{t("receipt.loyalty", { amount: formatPaise(b.loyaltyPaise) })}</div>}
      {b.offerPaise > 0 && b.offerLabel && <div className="text-[11px]">{t("receipt.offer", { label: b.offerLabel, amount: formatPaise(b.offerPaise) })}</div>}
      {gst && (
        <>
          <Row label={t("receipt.taxable")} v={b.taxablePaise} />
          {b.cgstPaise > 0 && <Row label="CGST" v={b.cgstPaise} />}
          {b.sgstPaise > 0 && <Row label="SGST" v={b.sgstPaise} />}
          {b.igstPaise > 0 && <Row label="IGST" v={b.igstPaise} />}
        </>
      )}
      {b.roundoffPaise !== 0 && <Row label={t("receipt.roundoff")} v={b.roundoffPaise} />}
      <div className="flex justify-between text-[14px] font-bold"><span>{t("receipt.total")}</span><span>{formatPaise(b.totalPaise)}</span></div>
      {b.payments.map((p, i) => <Row key={i} label={t(`pay.${p.mode}`)} v={p.amountPaise} />)}
      {!gst && biz.gstStatus === "composition" && <div className="mt-1 text-[11px]">{t("receipt.composition")}</div>}
      {b.extras.followUpOn && <div className="mt-1 font-bold">{t("receipt.followUp", { date: b.extras.followUpOn.split("-").reverse().join("/") })}</div>}
      {b.extras.alterationDue && <div className="mt-1 font-bold">{t("receipt.alteration", { date: b.extras.alterationDue.split("-").reverse().join("/") })}</div>}
      {r.footer && <div className="mt-2 text-center">{r.footer}</div>}
      <div className="mt-1 text-center text-[10px]">{t("receipt.servedByUser", { name: b.userName })}</div>
    </div>
  );
}

function Row({ label, v }: { label: string; v: number }) {
  return <div className="flex justify-between"><span>{label}</span><span>{formatPaise(v)}</span></div>;
}
