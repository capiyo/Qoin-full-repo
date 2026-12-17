import React, { forwardRef } from "react";
import {
  Text as NativeText,
  TextInput as NativeTextInput,
  type TextProps,
  type TextInputProps,
  StyleSheet,
} from "react-native";

function familyFor(style: TextProps["style"] | TextInputProps["style"]) {
  const flat = StyleSheet.flatten(style) ?? {};
  const weight = String((flat as { fontWeight?: string | number }).fontWeight ?? "400");
  if (weight === "bold" || ["700", "800", "900"].includes(weight)) return "DMSans_700Bold";
  if (["500", "600"].includes(weight)) return "DMSans_500Medium";
  return "DMSans_400Regular";
}

export const Text = forwardRef<NativeText, TextProps>(function FunspotText({ style, ...props }, ref) {
  return <NativeText ref={ref} {...props} style={[style, { fontFamily: familyFor(style) }]} />;
});

export const TextInput = forwardRef<NativeTextInput, TextInputProps>(function FunspotTextInput({ style, ...props }, ref) {
  return <NativeTextInput ref={ref} {...props} style={[style, { fontFamily: "DMSans_400Regular" }]} />;
});
