import type { JSX } from "@solidjs/web";
import { createSignal, onSettled } from "solid-js";

const VISIBLE_THRESHOLD = 0.2;

type RevealProps = {
  children: JSX.Element;
  class?: string;
};

/** Plays its children's entrance animations once they scroll into view. */
export const Reveal = (props: RevealProps) => {
  const [element, setElement] = createSignal<HTMLDivElement>();
  const [isVisible, setIsVisible] = createSignal(false);

  onSettled(() => {
    const maybeElement = element();

    if (!maybeElement) {
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setIsVisible(true);
          observer.disconnect();
        }
      },
      { threshold: VISIBLE_THRESHOLD },
    );

    observer.observe(maybeElement);

    return () => observer.disconnect();
  });

  return (
    <div
      ref={setElement}
      class={["reveal", props.class, { "is-visible": isVisible() }]}
    >
      {props.children}
    </div>
  );
};
