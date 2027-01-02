"use client"

import * as React from "react"
import { Select as BaseSelect } from "@base-ui/react/select"
import { Select as SelectPrimitive } from "@animate-ui/react/primitives/base-ui/select"
import { cn } from "cn"
import { menuMotion, menuSurface } from "@/components/ui/overlay-styles"
import { instantPopupOpacity, useUiTransition } from "@/components/ui/ui-motion"

import { CheckIcon, ChevronDownIcon, ChevronUpIcon } from "lucide-react"

// The animated highlight reads the option animations and observes their bounds.
const canAnimateOptions = typeof Element !== "undefined"
  && typeof Element.prototype.getAnimations === "function"
  && typeof ResizeObserver !== "undefined"
const SelectParts = canAnimateOptions ? SelectPrimitive : BaseSelect

function Select({ onValueChange, ...props }: Omit<BaseSelect.Root.Props<string>, "onValueChange"> & {
  onValueChange: (value: string) => void
}) {
  // Keep the option labels (including project names and avatars) in a closed trigger.
  const items = Object.create(null) as Record<string, React.ReactNode>
  React.Children.forEach(props.children, content => {
    if (!React.isValidElement<{ children: React.ReactNode }>(content) || content.type !== SelectContent) return
    React.Children.forEach(content.props.children, item => {
      if (React.isValidElement<{ value: string; children: React.ReactNode }>(item) && item.type === SelectItem) {
        items[item.props.value] = item.props.children
      }
    })
  })
  return <SelectParts.Root<string> items={items} {...props} onValueChange={value => { if (value !== null) onValueChange(value) }} />
}

function SelectGroup({ className, ...props }: SelectPrimitive.Group.Props) {
  return (
    <SelectParts.Group
      data-slot="select-group"
      className={cn("scroll-my-1 p-1", className)}
      {...props}
    />
  )
}

function SelectValue({ className, ...props }: BaseSelect.Value.Props) {
  // The upstream value crossfade uses blur and ignores reduced motion.
  return (
    <BaseSelect.Value
      data-slot="select-value"
      className={cn("flex flex-1 text-left", className)}
      {...props}
    />
  )
}

function SelectTrigger({
  className,
  size = "default",
  children,
  ...props
}: SelectPrimitive.Trigger.Props & {
  size?: "sm" | "default"
}) {
  return (
    <SelectParts.Trigger
      data-slot="select-trigger"
      data-size={size}
      className={cn(
        "border-input data-placeholder:text-muted-foreground dark:bg-input/30 dark:hover:bg-input/50 focus-visible:border-ring focus-visible:ring-ring/50 aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 aria-invalid:border-destructive dark:aria-invalid:border-destructive/50 gap-1.5 rounded-lg border bg-transparent py-2 pr-2 pl-2.5 text-sm transition-colors select-none focus-visible:ring-3 aria-invalid:ring-3 data-[size=default]:h-8 data-[size=sm]:h-7 data-[size=sm]:rounded-[min(var(--radius-md),10px)] *:data-[slot=select-value]:flex *:data-[slot=select-value]:gap-1.5 [&_svg:not([class*='size-'])]:size-4 flex w-fit items-center justify-between whitespace-nowrap outline-none disabled:cursor-not-allowed disabled:opacity-50 *:data-[slot=select-value]:line-clamp-1 *:data-[slot=select-value]:flex *:data-[slot=select-value]:items-center [&_svg]:pointer-events-none [&_svg]:shrink-0",
        className
      )}
      {...props}
    >
      {children}
      <SelectParts.Icon>
        <ChevronDownIcon className="text-muted-foreground size-4 pointer-events-none" />
      </SelectParts.Icon>
    </SelectParts.Trigger>
  )
}

function SelectContent({
  className,
  children,
  side = "bottom",
  sideOffset = 4,
  align = "center",
  alignOffset = 0,
  alignItemWithTrigger = true,
  ...props
}: SelectPrimitive.Popup.Props &
  Pick<
    SelectPrimitive.Positioner.Props,
    "align" | "alignOffset" | "side" | "sideOffset" | "alignItemWithTrigger"
  >) {
  const transition = useUiTransition()
  return (
    <SelectParts.Portal>
      <SelectParts.Positioner
        side={side}
        sideOffset={sideOffset}
        align={align}
        alignOffset={alignOffset}
        alignItemWithTrigger={alignItemWithTrigger}
        className="isolate z-50"
      >
        <SelectParts.Popup
          {...(canAnimateOptions ? { transition, exitTransition: transition } : {})}
          data-slot="select-content"
          data-align-trigger={alignItemWithTrigger}
          className={cn(
            menuSurface,
            canAnimateOptions ? instantPopupOpacity : menuMotion,
            "min-w-36 isolate w-(--anchor-width)",
            className
          )}
          {...props}
        >
          <SelectScrollUpButton />
          <SelectParts.List>{children}</SelectParts.List>
          <SelectScrollDownButton />
        </SelectParts.Popup>
      </SelectParts.Positioner>
    </SelectParts.Portal>
  )
}

function SelectLabel({
  className,
  ...props
}: SelectPrimitive.GroupLabel.Props) {
  return (
    <SelectParts.GroupLabel
      data-slot="select-label"
      className={cn("text-muted-foreground px-1.5 py-1 text-xs", className)}
      {...props}
    />
  )
}

function SelectItem({
  className,
  children,
  ...props
}: SelectPrimitive.Item.Props) {
  return (
    <SelectParts.Item
      data-slot="select-item"
      className={cn(
        "focus:bg-accent focus:text-accent-foreground not-data-[variant=destructive]:focus:**:text-accent-foreground gap-1.5 rounded-md py-1 pr-8 pl-1.5 text-sm [&_svg:not([class*='size-'])]:size-4 *:[span]:last:flex *:[span]:last:items-center *:[span]:last:gap-2 relative flex w-full cursor-default items-center outline-hidden select-none data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0",
        className
      )}
      {...props}
    >
      <SelectParts.ItemText className="flex flex-1 gap-2 shrink-0 whitespace-nowrap">
        {children}
      </SelectParts.ItemText>
      <BaseSelect.ItemIndicator
        render={<span className="pointer-events-none absolute right-2 flex size-4 items-center justify-center" />}
      >
        <CheckIcon
          className=" pointer-events-none"
        />
      </BaseSelect.ItemIndicator>
    </SelectParts.Item>
  )
}

function SelectSeparator({
  className,
  ...props
}: SelectPrimitive.Separator.Props) {
  return (
    <SelectParts.Separator
      data-slot="select-separator"
      className={cn("bg-border -mx-1 my-1 h-px pointer-events-none", className)}
      {...props}
    />
  )
}

function SelectScrollUpButton({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.ScrollUpArrow>) {
  return (
    <SelectParts.ScrollUpArrow
      data-slot="select-scroll-up-button"
      className={cn("bg-popover z-10 flex cursor-default items-center justify-center py-1 [&_svg:not([class*='size-'])]:size-4 top-0 w-full", className)}
      {...props}
    >
      <ChevronUpIcon
      />
    </SelectParts.ScrollUpArrow>
  )
}

function SelectScrollDownButton({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.ScrollDownArrow>) {
  return (
    <SelectParts.ScrollDownArrow
      data-slot="select-scroll-down-button"
      className={cn("bg-popover z-10 flex cursor-default items-center justify-center py-1 [&_svg:not([class*='size-'])]:size-4 bottom-0 w-full", className)}
      {...props}
    >
      <ChevronDownIcon
      />
    </SelectParts.ScrollDownArrow>
  )
}

export {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectScrollDownButton,
  SelectScrollUpButton,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
}
