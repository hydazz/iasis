import type { ComponentProps, ReactNode } from "react";

import { cn } from "@/lib/utils";

function PageSection({ children, className, ...props }: ComponentProps<"section">) {
  return (
    <section className="my-(--site-block)" {...props}>
      <div className={cn("site-container px-(--site-pad)", className)}>{children}</div>
    </section>
  );
}

function FramedSection({ className, ...props }: ComponentProps<"section">) {
  return <section className={cn("site-container frame my-(--site-gap)", className)} {...props} />;
}

type SplitSectionProps = Omit<ComponentProps<"section">, "className"> & {
  aside: ReactNode;
  className?: string;
  // The aside fills its half edge to edge.
  bleed?: boolean;
};

function SplitSection({ aside, bleed, children, className, ...props }: SplitSectionProps) {
  return (
    <FramedSection className="grid md:grid-cols-2" {...props}>
      <div className={cn("site-cell flex flex-col justify-center gap-5", className)}>
        {children}
      </div>
      <div
        className={cn(
          "relative flex min-w-0 border-t md:border-t-0 md:border-l",
          !bleed && "site-cell items-center",
        )}
      >
        {aside}
      </div>
    </FramedSection>
  );
}

type PageHeaderProps = {
  title: ReactNode;
  id?: string;
  level?: 1 | 2;
  children?: ReactNode;
  className?: string;
};

function PageHeader({ children, className, id, level = 2, title }: PageHeaderProps) {
  const Heading = level === 1 ? "h1" : "h2";
  return (
    <div className={cn("flex flex-col gap-4", className)}>
      <Heading id={id}>{title}</Heading>
      {children ? <Lead>{children}</Lead> : null}
    </div>
  );
}

function Lead({ className, ...props }: ComponentProps<"p">) {
  return (
    <p
      className={cn(
        "max-w-[44ch] text-lg leading-relaxed text-pretty text-muted-foreground",
        className,
      )}
      {...props}
    />
  );
}

export { FramedSection, Lead, PageHeader, PageSection, SplitSection };
