import { Link } from "@tanstack/react-router";

import { Logo } from "@/components/logo";
import { navItems, siteSettings } from "@/content";

const linkClass = "w-fit text-muted-foreground hover:text-foreground";

function SiteFooter() {
  return (
    <footer
      id="site-footer"
      className="site-container frame grid gap-10 border-b-0 px-(--site-pad) pt-12 pb-16 text-sm after:hidden md:grid-cols-[1fr_auto_auto] md:gap-x-20"
    >
      <Logo className="self-start" />
      <nav aria-label="Pages" className="grid content-start gap-2.5">
        {navItems.map((item) => (
          <Link
            key={item.href}
            to={item.href}
            activeOptions={{ exact: true }}
            className={linkClass}
          >
            {item.label}
          </Link>
        ))}
        <Link to="/waitlist" className={linkClass}>
          Join Waitlist
        </Link>
      </nav>
      <nav aria-label="Project" className="grid content-start gap-2.5">
        <a href={siteSettings.repository} className={linkClass}>
          GitHub
        </a>
        <Link to="/notices" className={linkClass}>
          Notices
        </Link>
        <a href={siteSettings.emailHref} className={linkClass}>
          {siteSettings.email}
        </a>
      </nav>
    </footer>
  );
}

export { SiteFooter };
