import type { SVGProps } from "react";
import { siGithub } from "simple-icons";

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
