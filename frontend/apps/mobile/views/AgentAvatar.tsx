import { Text, View } from "react-native";
import { getAgentAvatarDesign } from "../../../packages/agent-avatars/src";

export default function AgentAvatar({ identity, size = 38 }: { identity: string; size?: number }) {
  const design = getAgentAvatarDesign(identity);
  return (
    <View accessibilityLabel="Agent avatar" style={{ width: size, height: size, borderRadius: size * 0.34, backgroundColor: design.background, alignItems: "center", justifyContent: "center", borderWidth: 1, borderColor: "rgba(255,255,255,0.22)", overflow: "hidden" }}>
      <View style={{ position: "absolute", width: size * 0.72, height: size * 0.72, borderRadius: size, borderWidth: Math.max(1, size * 0.055), borderColor: "rgba(255,255,255,0.18)" }} />
      <Text style={{ color: design.foreground, fontSize: size * 0.58, fontWeight: "800", lineHeight: size * 0.72 }}>{design.mark}</Text>
    </View>
  );
}
