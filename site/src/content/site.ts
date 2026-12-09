export const siteSettings = {
  name: "Iasis",
  description:
    "Iasis was built to take the manual work out of erasing, updating and deploying Apple devices, but there's no reason to stop there.",
  url: "https://iasis.tools",
  email: "bench@iasis.tools",
  emailHref: "mailto:bench@iasis.tools",
  repository: "https://github.com/hydazz/iasis",
} as const;

const source = `${siteSettings.repository}/blob/main`;

export const guides = {
  operating: `${source}/apps/README.md`,
  sharing: `${source}/apps/README.md#usb-internet-sharing`,
  mainboard: `${source}/hardware/boards/iasis/README.md`,
  boardFiles: `${siteSettings.repository}/tree/main/hardware/boards/iasis`,
  case: `${source}/hardware/case/README.md`,
  setup: `${source}/apps/README.md#iphone-and-ipad-setup`,
  mac: `${source}/apps/macos/README.md#install`,
  windows: `${source}/crates/iasis/README.md#windows`,
  linux: `${source}/crates/iasis/README.md#linux`,
  cli: `${source}/crates/iasis/README.md#cli`,
  report: `${source}/crates/iasis/README.md#save-a-diagnostic-report`,
  api: `${source}/crates/api/README.md`,
  firmware: `${source}/crates/firmware/README.md`,
  license: `${source}/LICENSE`,
} as const;
