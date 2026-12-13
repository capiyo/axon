import { Text, View } from "react-native";
import { useFutureTheme } from "../theme-provider";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
  const { theme } = useFutureTheme();
  return (
    <View accessibilityLabel="Search" style={{ flex: 1, paddingHorizontal: 14, paddingTop: 16 }}>
      <Text style={{ color: theme.color.textMuted, fontSize: 12 }}>Search Future by name, topic, or skill.</Text>
    </View>
  );
}
