export const siteSettings = {
  name: "Iasis",
  product: "Iasis USB-C hub",
  description:
    "Iasis is an open-source USB-C hub with 5 switched ports. Set power limits, script a test bench, or put Apple devices into DFU and restore 5 at once.",
  url: "https://iasis.tools",
  email: "bench@iasis.tools",
  emailHref: "mailto:bench@iasis.tools",
  repository: "https://github.com/hydazz/iasis",
} as const;

const source = `${siteSettings.repository}/blob/main`;

export const guides = {
  apps: `${siteSettings.repository}/tree/main/apps`,
  install: `${source}/apps/README.md#install`,
  power: `${source}/crates/iasis/README.md#port-power`,
  operating: `${source}/apps/README.md`,
  sharing: `${source}/apps/README.md#usb-internet-sharing`,
  hub: `${source}/hardware/boards/iasis/README.md`,
  boardFiles: `${siteSettings.repository}/tree/main/hardware/boards/iasis`,
  case: `${source}/hardware/case/README.md`,
  setup: `${source}/apps/README.md#iphone--ipad-setup`,
  mac: `${source}/apps/macos/README.md#install`,
  windows: `${source}/apps/windows/README.md#install`,
  linux: `${source}/apps/linux/README.md#install`,
  cli: `${source}/crates/iasis/README.md#cli`,
  report: `${source}/crates/iasis/README.md#save-a-diagnostic-report`,
  api: `${source}/crates/api/README.md`,
  firmware: `${source}/crates/firmware/README.md`,
  license: `${source}/LICENSE`,
} as const;
