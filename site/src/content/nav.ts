type NavItem = {
  label: string;
  href: "/" | "/hardware" | "/software" | "/apple-deployment" | "/docs";
};

export const navItems = [
  { label: "Home", href: "/" },
  { label: "Hardware", href: "/hardware" },
  { label: "Software", href: "/software" },
  { label: "Apple Deployment", href: "/apple-deployment" },
  { label: "Docs", href: "/docs" },
] satisfies NavItem[];
