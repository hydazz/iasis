import { ArrowUpRight } from "lucide-react";
import type { ReactNode } from "react";

import { textLink } from "@/components/ui/button";

export function GuideLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a className={textLink} href={href}>
      {children} <ArrowUpRight data-icon="inline-end" />
    </a>
  );
}
