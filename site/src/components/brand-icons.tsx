import type { SVGProps } from "react";
import { siApple, siGithub, siLinux } from "simple-icons";

type IconProps = SVGProps<SVGSVGElement>;

function SimpleIcon({ path, ...props }: IconProps & { path: string }) {
  return (
    <svg aria-hidden="true" viewBox="0 0 24 24" fill="currentColor" {...props}>
      <path d={path} />
    </svg>
  );
}

export function GitHubIcon(props: IconProps) {
  return <SimpleIcon path={siGithub.path} {...props} />;
}

function AppleIcon(props: IconProps) {
  return <SimpleIcon path={siApple.path} {...props} />;
}

function LinuxIcon(props: IconProps) {
  return <SimpleIcon path={siLinux.path} {...props} />;
}

// Simple Icons doesn't carry Microsoft marks; this is the plain four-pane window.
function WindowsIcon(props: IconProps) {
  return (
    <SimpleIcon
      path="M0 0h11.4v11.4H0zm12.6 0H24v11.4H12.6zM0 12.6h11.4V24H0zm12.6 0H24V24H12.6z"
      {...props}
    />
  );
}

export const platformIcons = { macOS: AppleIcon, Windows: WindowsIcon, Linux: LinuxIcon };
