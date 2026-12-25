import { QueryClientProvider } from "@tanstack/react-query";
import { MotionConfig } from "motion/react";
import { useEffect } from "react";
import { Toaster } from "@/components/ui/sonner";
import { TOAST_MS, TOAST_VISIBLE } from "@/lib/actor-toast";
import { TooltipProvider } from "@/components/ui/tooltip";
import { startLocaleSync } from "@/lib/locale";
import { queryClient } from "@/lib/query";
import { AppShell } from "@/app/AppShell";
import { ThemeSync } from "@/app/ThemeControls";
import { SetupGate } from "@/views/setup/SetupGate";

/** R38: one listener for the locale overrides; date formatters read the store and subscribe themselves. */
function LocaleSync() {
  useEffect(startLocaleSync, []);
  return null;
}

export default function App() {
  return (
    <>
      <LocaleSync />
      <ThemeSync />
      {/* Motion honours the OS "Reduce motion" setting for transforms and layout (R37); the
          animate-ui files branch on useReducedMotion() for blur, 3D and shared-layout slides. */}
      <MotionConfig reducedMotion="user">
        <QueryClientProvider client={queryClient}>
          <TooltipProvider delayDuration={400}>
            <SetupGate>
              <AppShell />
            </SetupGate>
            <Toaster position="bottom-left" closeButton={false} visibleToasts={TOAST_VISIBLE} duration={TOAST_MS} offset={16} />
          </TooltipProvider>
        </QueryClientProvider>
      </MotionConfig>
    </>
  );
}
