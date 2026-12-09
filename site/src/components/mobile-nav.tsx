import { Link } from "@tanstack/react-router";
import { MenuIcon, XIcon } from "lucide-react";
import { useEffect, useState } from "react";

import { GitHubIcon } from "@/components/brand-icons";
import { Button } from "@/components/ui/button";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@/components/ui/sheet";
import { navItems, siteSettings } from "@/content";

const linkClass =
  "flex min-h-11 items-center gap-2.5 rounded-lg px-3 text-base font-medium hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring aria-[current=page]:bg-accent";

function MobileNav() {
  const [open, setOpen] = useState(false);

  // Closing the sheet releases keyboard focus when the desktop navigation appears.
  useEffect(() => {
    const desktop = window.matchMedia("(min-width: 48rem)");
    const closeOnDesktop = () => {
      if (desktop.matches) setOpen(false);
    };
    desktop.addEventListener("change", closeOnDesktop);
    return () => desktop.removeEventListener("change", closeOnDesktop);
  }, []);

  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetTrigger
        render={
          <Button
            variant="ghost"
            size="icon"
            className="rounded-full md:hidden"
            aria-label="Open navigation"
          />
        }
      >
        <MenuIcon />
      </SheetTrigger>
      <SheetContent showCloseButton={false} className="gap-0 pb-[env(safe-area-inset-bottom)]">
        <SheetHeader className="flex-row items-center justify-between border-b p-4">
          <SheetTitle>Menu</SheetTitle>
          <SheetClose render={<Button variant="ghost" size="icon" aria-label="Close navigation" />}>
            <XIcon />
          </SheetClose>
        </SheetHeader>
        <nav aria-label="Main navigation" className="p-3">
          <ul className="flex flex-col gap-1">
            {navItems.map((item) => (
              <li key={item.href}>
                <Link
                  to={item.href}
                  activeOptions={{ exact: true }}
                  onClick={() => setOpen(false)}
                  className={linkClass}
                >
                  {item.label}
                </Link>
              </li>
            ))}
            <li>
              <a href={siteSettings.repository} className={linkClass}>
                <GitHubIcon className="size-4" />
                GitHub
              </a>
            </li>
          </ul>
        </nav>
      </SheetContent>
    </Sheet>
  );
}

export { MobileNav };
