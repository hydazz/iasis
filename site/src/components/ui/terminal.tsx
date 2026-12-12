import { Check, Copy, TerminalIcon } from "lucide-react";
import { Fragment, useEffect, useState, type Ref } from "react";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

function CopyButton({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return undefined;
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={label}
        className="-my-0.5 text-muted-foreground"
        onClick={() =>
          navigator.clipboard.writeText(text).then(
            () => setCopied(true),
            () => {},
          )
        }
      >
        {copied ? <Check /> : <Copy />}
      </Button>
      <span role="status" className="sr-only">
        {copied ? "Copied." : ""}
      </span>
    </>
  );
}

const code = "font-mono text-[0.8125rem] leading-relaxed whitespace-pre-wrap";

// Wrap long commands between arguments, and long JSON after a comma.
function Wrapping({ text }: { text: string }) {
  return text.split(" ").map((word, i) => (
    <Fragment key={i}>
      {i > 0 && " "}
      <span className="whitespace-nowrap">
        {word.split(",").map((part, j) => (
          <Fragment key={j}>
            {j > 0 && (
              <>
                ,<wbr />
              </>
            )}
            {part}
          </Fragment>
        ))}
      </span>
    </Fragment>
  ));
}

export function Terminal({
  title,
  command,
  prompt = false,
  output,
  outputLabel,
  ref,
  className,
}: {
  title: string;
  command: string;
  // Shell commands get a `$` prompt.
  prompt?: boolean;
  output?: string;
  outputLabel?: string;
  ref?: Ref<HTMLElement>;
  className?: string;
}) {
  return (
    <figure
      ref={ref}
      className={cn(
        "w-full max-w-lg overflow-hidden rounded-xl border bg-card text-card-foreground shadow-xs",
        className,
      )}
    >
      <figcaption className="flex items-center gap-2 border-b px-4 py-2.5 text-xs text-muted-foreground">
        <TerminalIcon aria-hidden="true" className="size-3.5" />
        {title}
      </figcaption>
      <div className="flex items-start gap-3 py-3 pr-3 pl-4">
        <pre className={cn(code, "min-w-0 flex-1", prompt && "pl-[2ch] -indent-[2ch]")}>
          <code>
            {prompt && <span className="text-muted-foreground select-none">$ </span>}
            <Wrapping text={command} />
          </code>
        </pre>
        <CopyButton text={command} label={prompt ? "Copy command" : "Copy API request"} />
      </div>
      {output && (
        <div className="flex flex-col gap-1 border-t bg-muted/40 px-4 py-3">
          {outputLabel && <span className="text-xs text-muted-foreground">{outputLabel}</span>}
          <pre className={code}>
            <code>{output}</code>
          </pre>
        </div>
      )}
    </figure>
  );
}
