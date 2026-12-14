import React, { forwardRef } from "react";
import {
  Text as NativeText,
  TextInput as NativeTextInput,
  type TextProps,
  type TextInputProps,
} from "react-native";
import { DMSans_400Regular, DMSans_500Medium, DMSans_700Bold } from "@expo-google-fonts/dm-sans";

function familyFor(style: TextProps["style"] | TextInputProps["style"]) {
  const flat = Array.isArray(style) ? Object.assign({}, ...style.filter(Boolean)) : (style ?? {});
  const weight = String((flat as { fontWeight?: string | number }).fontWeight ?? "400");
  if (weight === "bold" || Number(weight) >= 600) return DMSans_700Bold;
  if (Number(weight) >= 500) return DMSans_500Medium;
  return DMSans_400Regular;
}

export const Text = forwardRef<NativeText, TextProps>(function FunspotText({ style, ...props }, ref) {
  return <NativeText ref={ref} {...props} style={[style, { fontFamily: familyFor(style) }]} />;
});

export const TextInput = forwardRef<NativeTextInput, TextInputProps>(function FunspotTextInput({ style, ...props }, ref) {
  return <NativeTextInput ref={ref} {...props} style={[style, { fontFamily: DMSans_400Regular }]} />;
});
