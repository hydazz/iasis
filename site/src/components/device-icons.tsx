import { createLucideIcon } from "lucide-react";

// The Lucide glyphs include a home button.
export const PhoneIcon = createLucideIcon({
  name: "iphone",
  size: 24,
  node: [["rect", { x: "6", y: "2", width: "12", height: "20", rx: "2.5", key: "screen" }]],
});

export const TabletIcon = createLucideIcon({
  name: "ipad",
  size: 24,
  node: [["rect", { x: "4", y: "2", width: "16", height: "20", rx: "2", key: "screen" }]],
});
