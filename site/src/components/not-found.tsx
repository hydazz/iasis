import { Link } from "@tanstack/react-router";

import { PageHeader, PageSection } from "@/components/page-section";
import { buttonVariants } from "@/components/ui/button";
import { cn } from "@/lib/utils";

function NotFoundPage() {
  return (
    <PageSection className="flex min-h-[50svh] flex-col justify-center gap-8">
      <PageHeader level={1} title="Page Not Found" />
      <Link to="/" className={cn(buttonVariants({ variant: "outline", size: "lg" }), "w-fit")}>
        Back to Home
      </Link>
    </PageSection>
  );
}

export { NotFoundPage };
