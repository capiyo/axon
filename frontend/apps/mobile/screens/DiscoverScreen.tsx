import { useState } from "react";
import { TextInput, View } from "react-native";
import { useFutureTheme } from "../theme-provider";

type ApiRequest = <T>(path: string, init?: RequestInit) => Promise<T>;

export default function DiscoverScreen(_props: { request: ApiRequest; userId: string }) {
  const { theme } = useFutureTheme();
  const [query, setQuery] = useState("");
  return (
    <View accessibilityLabel="Search" style={{ flex:  1, paddingHorizontal: 14, paddingTop: 16 }}>
      <TextInput
        accessibilityLabel="Search"
        value={query}
        onChangeText={setQuery}
        placeholder="Search"
        placeholderTextColor={theme.color.textMuted}
        returnKeyType="search"
        autoCapitalize="none"
        style={{ minHeight: 46, paddingHorizontal: 15, borderRadius: 14, color: theme.color.text, backgroundColor: theme.color.surfaceRaised, fontSize: 13 }}
      />
    </View>
  );
}
