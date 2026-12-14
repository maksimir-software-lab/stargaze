import { For } from "solid-js";

const WORD_STAGGER_IN_SECONDS = 0.08;

type HeadlineProps = {
  lines: string[];
  level?: "h1" | "h2";
  delayInSeconds?: number;
};

/** A headline whose words rise in one after another; later lines are quieter. */
export const Headline = (props: HeadlineProps) => {
  const words = () =>
    props.lines
      .flatMap((line, lineIndex) => line.split(" ").map((word) => ({ word, lineIndex })))
      .map((entry, wordIndex) => ({
        ...entry,
        delayInSeconds: (props.delayInSeconds ?? 0) + wordIndex * WORD_STAGGER_IN_SECONDS,
      }));
  const lines = () =>
    props.lines.map((_, lineIndex) => words().filter((entry) => entry.lineIndex === lineIndex));
  const content = () => (
    <For each={lines()}>
      {(lineWords, lineIndex) => (
        <span class={["headline-line", { "is-quiet": lineIndex() > 0 }]}>
          <For each={lineWords}>
            {(entry) => (
              <span class="word" style={{ "--delay": `${entry.delayInSeconds}s` }}>
                {entry.word}
              </span>
            )}
          </For>
        </span>
      )}
    </For>
  );

  return props.level === "h1" ? (
    <h1 class="headline headline-hero" aria-label={props.lines.join(" ")}>{content()}</h1>
  ) : (
    <h2 class="headline">{content()}</h2>
  );
};
