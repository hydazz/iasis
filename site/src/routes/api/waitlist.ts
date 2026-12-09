import { createFileRoute } from "@tanstack/react-router";
import { env } from "cloudflare:workers";

export const Route = createFileRoute("/api/waitlist")({
  server: {
    handlers: {
      POST: async ({ request }) => {
        const form = await request.formData().catch(() => null);
        const field = form?.get("email");
        const email = typeof field === "string" ? field.trim() : "";
        if (email.length > 254 || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email)) {
          return new Response("Enter a valid email address.", { status: 400 });
        }

        try {
          await env.WAITLIST.prepare(
            "INSERT INTO waitlist (email) VALUES (?) ON CONFLICT (email) DO NOTHING",
          )
            .bind(email)
            .run();
        } catch {
          return new Response("Couldn't save your email. Try again.", { status: 503 });
        }
        return new Response("You're on the waitlist.");
      },
    },
  },
});
