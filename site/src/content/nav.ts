export type NavItem = {
  label: string;
  href: "/" | "/hardware" | "/software" | "/docs";
};

export const navItems = [
  { label: "Home", href: "/" },
  { label: "Hardware", href: "/hardware" },
  { label: "Software", href: "/software" },
  { label: "Docs", href: "/docs" },
] satisfies NavItem[];
