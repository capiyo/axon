import { FUTURE_GUEST_ARCHIVE, FUTURE_GUEST_PROFILE } from "../../../packages/contracts/src/guestPreview";
import { Pressable, Text, View } from "react-native";
import { useFutureTheme } from "../theme-provider";

export function GuestProfilePreview() {
  const { theme } = useFutureTheme();
  const muted = { color: theme.color.textMuted, fontSize: 11 as const };
  return <View style={{ marginTop: 18, paddingTop: 16, borderTopWidth: 1, borderTopColor: theme.color.border }}>
    <Text style={{ ...muted, fontWeight: "800", letterSpacing: 1 }}>SAMPLE PROFILE · PREVIEW ONLY</Text>
    <View style={{ flexDirection: "row", alignItems: "center", gap: 12, marginVertical: 12 }}>
      <View style={{ width: 44, height: 44, borderRadius: 22, backgroundColor: theme.color.surfaceRaised, alignItems: "center", justifyContent: "center" }}><Text style={{ color: theme.color.text, fontWeight: "800" }}>FG</Text></View>
      <View><Text style={{ color: theme.color.text, fontWeight: "800", fontSize: 14 }}>{FUTURE_GUEST_PROFILE.name}</Text><Text style={muted}>{FUTURE_GUEST_PROFILE.handle} · {FUTURE_GUEST_PROFILE.joined}</Text></View>
    </View>
    <Text style={{ color: theme.color.text, fontSize: 12, lineHeight: 19 }}>{FUTURE_GUEST_PROFILE.bio}</Text>
    <View style={{ flexDirection: "row", gap: 7, marginTop: 12 }}>
      {FUTURE_GUEST_PROFILE.stats.map(item => <View key={item.label} style={{ flex: 1, padding: 9, borderRadius: 10, backgroundColor: theme.color.surfaceRaised }}><Text style={{ color: theme.color.text, fontSize: 16, fontWeight: "800" }}>{item.value}</Text><Text style={muted}>{item.label}</Text></View>)}
    </View>
    <Text style={{ color: theme.color.text, fontWeight: "700", fontSize: 12, marginTop: 14 }}>Interests</Text>
    <Text style={{ ...muted, lineHeight: 18, marginTop: 4 }}>{FUTURE_GUEST_PROFILE.interests.join(" · ")}</Text>
    <Text style={{ color: theme.color.text, fontWeight: "700", fontSize: 12, marginTop: 14 }}>Recent sample activity</Text>
    {FUTURE_GUEST_PROFILE.activity.map((item, index) => <View key={item} style={{ flexDirection: "row", gap: 9, paddingVertical: 9, borderBottomWidth: 1, borderBottomColor: theme.color.border }}><Text style={muted}>{index + 1}.</Text><Text style={{ color: theme.color.text, fontSize: 12, flex: 1 }}>{item}</Text></View>)}
    <Text style={{ ...muted, marginTop: 12, lineHeight: 17 }}>Demonstration content only. It is not saved to your profile or connected to your account.</Text>
  </View>;
}

export function GuestArchivePreview({ onUse }: { onUse: (title: string) => void }) {
  const { theme } = useFutureTheme();
  return <View style={{ marginTop: 16, gap: 8 }}>
    <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}><Text style={{ color: theme.color.text, fontWeight: "800", fontSize: 12 }}>Explore sample sessions</Text><Text style={{ color: theme.color.textMuted, fontSize: 11 }}>20 examples</Text></View>
    {FUTURE_GUEST_ARCHIVE.map(item => <View key={item.id} style={{ padding: 12, borderRadius: 12, backgroundColor: theme.color.surface, borderWidth: 1, borderColor: theme.color.border }}>
      <View style={{ flexDirection: "row", justifyContent: "space-between", gap: 8 }}><Text style={{ flex: 1, color: theme.color.text, fontSize: 12, fontWeight: "700" }}>{item.title}</Text><Text style={{ color: theme.color.textMuted, fontSize: 10 }}>{item.category}</Text></View>
      <Text style={{ color: theme.color.textMuted, fontSize: 11, lineHeight: 17, marginTop: 6 }}>{item.description}</Text>
      <Pressable onPress={() => onUse(item.title)} style={{ alignSelf: "flex-start", paddingTop: 9 }}><Text style={{ color: theme.color.link, fontSize: 11, fontWeight: "800" }}>Start with this topic</Text></Pressable>
    </View>)}
    <Text style={{ color: theme.color.textMuted, fontSize: 11 }}>Examples are local previews; no saved conversation is created until you start one.</Text>
  </View>;
}
