import { ArrowUpRight } from "lucide-react";
import type { ReactNode } from "react";

import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from "@/components/ui/item";

export function ResourceLink({
  href,
  title,
  children,
}: {
  href: string;
  title: ReactNode;
  children?: ReactNode;
}) {
  return (
    <li>
      <Item
        render={<a href={href} />}
        className="rounded-none border-0 border-b px-0 py-4 hover:bg-transparent [&:hover_[data-slot=item-title]]:underline"
      >
        <ItemContent>
          <ItemTitle className="text-base underline-offset-4">{title}</ItemTitle>
          {children && <ItemDescription>{children}</ItemDescription>}
        </ItemContent>
        <ItemActions>
          <ArrowUpRight aria-hidden="true" className="size-4 text-muted-foreground" />
        </ItemActions>
      </Item>
    </li>
  );
}
