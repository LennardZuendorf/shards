import type { ComponentProps } from "react";
import { XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";

export function CloseButton({
  "aria-label": label = "Close",
  ...props
}: Omit<ComponentProps<typeof Button>, "children" | "variant" | "size">) {
  return (
    <Button variant="ghost" size="icon-sm" aria-label={label} {...props}>
      <XIcon aria-hidden />
    </Button>
  );
}
