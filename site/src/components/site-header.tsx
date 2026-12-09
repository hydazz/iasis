import { Link } from "@tanstack/react-router";

import { GitHubIcon } from "@/components/brand-icons";
import { Logo } from "@/components/logo";
import { MobileNav } from "@/components/mobile-nav";
import { buttonVariants } from "@/components/ui/button";
import { navItems, siteSettings } from "@/content";
import { cn } from "@/lib/utils";

const navLink = cn(
  buttonVariants({ variant: "ghost" }),
  "rounded-full px-3 text-muted-foreground aria-[current=page]:text-foreground",
);

function SiteHeader() {
  return (
    <header
      id="site-header"
      className="sticky top-0 z-40 border-b bg-background/80 backdrop-blur-lg backdrop-saturate-150"
    >
      <div className="site-container rails rail-junctions relative grid h-(--header-height) grid-cols-[1fr_auto] items-center gap-4 px-(--site-pad) md:grid-cols-[1fr_auto_1fr]">
        <Logo />
        <nav aria-label="Main navigation" className="hidden items-center gap-1 md:flex">
          {navItems.map((item) => (
            <Link
              key={item.href}
              to={item.href}
              activeOptions={{ exact: true }}
              className={navLink}
            >
              {item.label}
            </Link>
          ))}
        </nav>
        <div className="flex items-center gap-1.5 justify-self-end">
          <a
            href={siteSettings.repository}
            aria-label="Iasis on GitHub"
            className={cn(
              buttonVariants({ variant: "ghost", size: "icon" }),
              "hidden rounded-full md:inline-flex",
            )}
          >
            <GitHubIcon />
          </a>
          <Link to="/waitlist" className={cn(buttonVariants(), "rounded-full px-3.5")}>
            Join Waitlist
          </Link>
          <MobileNav />
        </div>
      </div>
    </header>
  );
}

export { SiteHeader };
