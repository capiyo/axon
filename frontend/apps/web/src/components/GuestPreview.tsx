import { FUTURE_GUEST_ARCHIVE, FUTURE_GUEST_PROFILE } from "../../../../packages/contracts/src/guestPreview";

const sectionStyle = { marginTop: 18, paddingTop: 16, borderTop: "1px solid var(--future-color-border)" } as const;
const muted = { color: "var(--future-color-text-muted)", fontSize: 11 } as const;

export function GuestProfilePreview() {
  return <section aria-label="Future sample profile" style={sectionStyle}>
    <p style={{ ...muted, fontWeight: 800, letterSpacing: ".08em" }}>SAMPLE PROFILE · PREVIEW ONLY</p>
    <div style={{ display: "flex", alignItems: "center", gap: 12, margin: "12px 0" }}>
      <div aria-hidden="true" style={{ width: 44, height: 44, borderRadius: "50%", display: "grid", placeItems: "center", background: "var(--future-color-surface-raised)", color: "var(--future-color-text)", fontWeight: 800 }}>FG</div>
      <div><strong>{FUTURE_GUEST_PROFILE.name}</strong><div style={muted}>{FUTURE_GUEST_PROFILE.handle} · {FUTURE_GUEST_PROFILE.joined}</div></div>
    </div>
    <p style={{ fontSize: 12, lineHeight: 1.6 }}>{FUTURE_GUEST_PROFILE.bio}</p>
    <div style={{ display: "grid", gridTemplateColumns: "repeat(3,minmax(0,1fr))", gap: 8, marginTop: 12 }}>
      {FUTURE_GUEST_PROFILE.stats.map(item => <div key={item.label} style={{ padding: 10, borderRadius: 10, background: "var(--future-color-surface-raised)" }}><strong style={{ display: "block", fontSize: 16 }}>{item.value}</strong><span style={muted}>{item.label}</span></div>)}
    </div>
    <div style={{ marginTop: 14 }}><strong style={{ fontSize: 12 }}>Interests</strong><p style={{ ...muted, lineHeight: 1.7 }}>{FUTURE_GUEST_PROFILE.interests.join(" · ")}</p></div>
    <div style={{ marginTop: 14 }}><strong style={{ fontSize: 12 }}>Recent sample activity</strong>
      {FUTURE_GUEST_PROFILE.activity.map((item, index) => <div key={item} style={{ display: "flex", gap: 10, padding: "9px 0", borderBottom: "1px solid var(--future-color-border)" }}><span style={muted}>{index + 1}.</span><span style={{ fontSize: 12 }}>{item}</span></div>)}
    </div>
    <p style={{ ...muted, marginTop: 12 }}>This is demonstration content only. It is not saved to your profile or connected to your account.</p>
  </section>;
}

export function GuestArchivePreview({ onUse }: { onUse: (title: string) => void }) {
  return <section aria-label="Sample archive conversations" style={{ marginTop: 16 }}>
    <div style={{ display: "flex", alignItems: "baseline", justifyContent: "space-between", gap: 10, marginBottom: 8 }}>
      <strong style={{ fontSize: 12 }}>Explore sample sessions</strong><span style={muted}>20 examples · preview only</span>
    </div>
    <div style={{ display: "grid", gap: 8 }}>
      {FUTURE_GUEST_ARCHIVE.map(item => <article key={item.id} style={{ padding: "12px 13px", borderRadius: 12, background: "var(--future-color-surface)", border: "1px solid var(--future-color-border)" }}>
        <div style={{ display: "flex", justifyContent: "space-between", gap: 10 }}><strong style={{ fontSize: 12 }}>{item.title}</strong><span style={{ ...muted, whiteSpace: "nowrap" }}>{item.category}</span></div>
        <p style={{ ...muted, lineHeight: 1.5, margin: "6px 0 9px" }}>{item.description}</p>
        <button type="button" onClick={() => onUse(item.title)} style={{ border: 0, padding: 0, background: "transparent", color: "var(--future-color-link)", fontSize: 11, fontWeight: 700, cursor: "pointer" }}>Start with this topic</button>
      </article>)}
    </div>
    <p style={{ ...muted, marginTop: 10 }}>Examples are local previews; they do not create saved conversations until you start one.</p>
  </section>;
}
