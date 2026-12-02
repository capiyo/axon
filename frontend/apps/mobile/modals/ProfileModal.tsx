import type { ReactNode } from "react";
import { Modal, Pressable, SafeAreaView, ScrollView, Text, View } from "react-native";
import { useFutureTheme } from "../theme-provider";
interface ProfileModalProps { visible: boolean; onClose: () => void; children: ReactNode; }
export default function ProfileModal({ visible, onClose, children }: ProfileModalProps) {
  const { mode, setMode, theme } = useFutureTheme();
  const nextMode = mode === "system" ? "dark" : mode === "dark" ? "light" : "system";
  const modeLabel = mode === "system" ? "System" : mode === "dark" ? "Dark" : "Light";
  return (
    <Modal visible={visible} transparent animationType="slide" statusBarTranslucent onRequestClose={onClose}>
      <View style={{ flex: 1, justifyContent: "flex-end", backgroundColor: theme.effects.overlay }}>
        <SafeAreaView style={{ flex: 1, justifyContent: "flex-end" }}>
          <View style={{ maxHeight: "94%", minHeight: "72%", overflow: "hidden", borderTopLeftRadius: 24, borderTopRightRadius: 24, backgroundColor: theme.color.canvas }}>
            <ScrollView contentContainerStyle={{ paddingHorizontal: 16, paddingTop: 14, paddingBottom: 30 }} keyboardShouldPersistTaps="handled">
              <Pressable accessibilityRole="button" accessibilityLabel={`Theme is ${modeLabel}. Switch to ${nextMode}.`} onPress={() => setMode(nextMode)} style={{ minHeight: 42, borderRadius: 12, paddingHorizontal: 13, marginBottom: 14, backgroundColor: theme.color.surfaceRaised, borderWidth: 1, borderColor: theme.color.border, flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                <Text style={{ color: theme.color.text, fontSize: 12, fontWeight: "700" }}>Appearance · {modeLabel}</Text>
                <Text style={{ color: theme.color.link, fontSize: 11, fontWeight: "800" }}>Change</Text>
              </Pressable>
              {children}
            </ScrollView>
          </View>
        </SafeAreaView>
      </View>
    </Modal>
  );
}
