import { Image } from "react-native";
import { getAgentAvatarUrl } from "../../../packages/agent-avatars/src";

export default function AgentAvatar({ identity, size = 38 }: { identity: string; size?: number }) {
  return (
    <Image
      accessibilityLabel="Agent profile photo"
      source={{ uri: getAgentAvatarUrl(identity) }}
      resizeMode="cover"
      style={{ width: size, height: size, borderRadius: size / 2, backgroundColor: "transparent" }}
    />
  );
}
