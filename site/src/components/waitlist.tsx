import { useState, type SubmitEvent } from "react";

import { Confetti } from "@/components/ui/confetti";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ShimmerButton } from "@/components/ui/shimmer-button";
import { Spinner } from "@/components/ui/spinner";

export function Waitlist() {
  const [status, setStatus] = useState<"idle" | "saving" | "saved" | "invalid" | "error">("idle");
  const [message, setMessage] = useState("");
  const [origin, setOrigin] = useState<{ x: number; y: number }>();

  async function join(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    if (status === "saving") return;
    setStatus("saving");
    setMessage("");
    try {
      const response = await fetch(form.action, { method: "POST", body: new FormData(form) });
      if (!response.ok) {
        const invalid = response.status === 400;
        setStatus(invalid ? "invalid" : "error");
        setMessage(
          invalid ? "Enter a valid email address." : "Couldn't save your email. Try again.",
        );
        return;
      }

      const confirmation = await response.text();
      const button = event.nativeEvent.submitter;
      if (button && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
        const rect = button.getBoundingClientRect();
        setOrigin({
          x: (rect.left + rect.width / 2) / innerWidth,
          y: (rect.top + rect.height / 2) / innerHeight,
        });
      }
      setStatus("saved");
      setMessage(confirmation);
    } catch {
      setStatus("error");
      setMessage("Couldn't reach the waitlist. Try again in a moment.");
    }
  }

  return (
    <div className="w-full max-w-md" id="waitlist">
      {status !== "saved" && (
        <form method="post" action="/api/waitlist" onSubmit={join}>
          <FieldGroup>
            <Field data-invalid={status === "invalid" || undefined}>
              <FieldLabel htmlFor="waitlist-email">Email Address</FieldLabel>
              <div className="flex gap-2">
                <Input
                  className="h-9 min-w-0 flex-1 bg-card"
                  id="waitlist-email"
                  name="email"
                  type="email"
                  autoComplete="email"
                  maxLength={254}
                  required
                  aria-invalid={status === "invalid" || undefined}
                  aria-describedby={
                    message ? "waitlist-purpose waitlist-error" : "waitlist-purpose"
                  }
                />
                <ShimmerButton type="submit" disabled={status === "saving"}>
                  {status === "saving" && <Spinner data-icon="inline-start" />}
                  {status === "saving" ? "Joining…" : "Join Waitlist"}
                </ShimmerButton>
              </div>
              {message && <FieldError id="waitlist-error">{message}</FieldError>}
            </Field>
          </FieldGroup>
        </form>
      )}
      <p className="text-sm" role="status">
        {status === "saved" ? message : ""}
      </p>
      {status === "saved" && origin && (
        <Confetti
          aria-hidden="true"
          className="pointer-events-none fixed inset-0 z-50 size-full"
          globalOptions={{ resize: true, useWorker: false, disableForReducedMotion: true }}
          options={{
            origin,
            particleCount: 42,
            spread: 58,
            startVelocity: 28,
            ticks: 85,
            scalar: 0.7,
          }}
        />
      )}
    </div>
  );
}
