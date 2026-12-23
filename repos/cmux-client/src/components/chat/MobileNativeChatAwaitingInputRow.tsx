import { memo } from "react";
import { Check, CornerDownRight, MessageSquareMore } from "lucide-react";
import type { AwaitingInput } from "../../protocol/event";
import { NativeChatProse } from "./NativeChatProse";

interface MobileNativeChatAwaitingInputRowProps {
  awaiting: AwaitingInput;
  pending: boolean;
}

export const MobileNativeChatAwaitingInputRow = memo(function MobileNativeChatAwaitingInputRow({
  awaiting,
  pending,
}: MobileNativeChatAwaitingInputRowProps) {
  const answerText = awaiting.answered?.trim() || null;

  // The dock right below shows the question with its answers; repeating the text here only pushed the
  // conversation off the screen.
  if (pending) {
    return (
      <div
        aria-live="polite"
        data-testid="awaiting-question-row"
        className="my-1.5 flex items-center gap-1.5 text-[12.5px] text-status-wait"
      >
        <MessageSquareMore className="w-3.5 h-3.5 shrink-0" />
        <span className="font-medium">Asking a question</span>
      </div>
    );
  }

  return (
    <div
      data-testid="resolved-question-row"
      className="my-1.5 py-2 px-3 rounded-lg border border-line bg-sidebar/70 space-y-1 min-w-0"
    >
      <div className="flex items-center gap-1.5 text-[11.5px] text-muted">
        <MessageSquareMore className="w-3.5 h-3.5 shrink-0 text-dim" />
        <span className="font-medium">Asked a question</span>
        <span className="ml-auto inline-flex items-center gap-1 text-[11px] text-dim font-medium">
          <Check className="w-3 h-3 text-status-ok" />
          Answered
        </span>
      </div>

      {awaiting.prompt && (
        <div className="pl-5 text-[13px] text-fg-soft leading-snug min-w-0">
          <NativeChatProse content={awaiting.prompt} compact />
        </div>
      )}

      {answerText && answerText !== "Answered" && (
        <div className="pl-5 pt-0.5 flex items-start gap-1.5 min-w-0">
          <CornerDownRight className="w-3.5 h-3.5 text-dim shrink-0 mt-0.5" />
          <div className="text-[12.5px] text-fg bg-surface border border-line rounded-md px-2.5 py-1 min-w-0 break-words">
            <NativeChatProse content={answerText} compact />
          </div>
        </div>
      )}
    </div>
  );
});
