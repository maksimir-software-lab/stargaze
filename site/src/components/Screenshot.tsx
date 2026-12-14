import { createSignal, For } from "solid-js";

const SKY = {
  label: "Local sky",
  source: `${import.meta.env.BASE_URL}shots/sky.jpg`,
  alt: "The Milky Way above the mountains around Sarajevo at dusk in Stargaze",
  caption: "See how hills and city lights shape the sky from your location.",
};

const VIEWS = [
  SKY,
  {
    label: "Andromeda",
    source: `${import.meta.env.BASE_URL}shots/andromeda.jpg`,
    alt: "Stargaze following the Andromeda Galaxy with its brightness, position and size in the details panel",
    caption: "Explore 2.3 million stars and zoom in on galaxies and nebulae.",
  },
];

export const Screenshot = () => {
  const [selectedView, setSelectedView] = createSignal(SKY);

  return (
    <figure id="sky">
      <div class="screenshots">
        <For each={VIEWS}>
          {(view) => (
            <img
              src={view.source}
              alt={view.alt}
              width="1280"
              height="820"
              aria-hidden={selectedView().source === view.source ? "false" : "true"}
            />
          )}
        </For>
      </div>
      <figcaption>
        <div class="view-picker" role="group" aria-label="App screenshots">
          <For each={VIEWS}>
            {(view) => (
              <button
                type="button"
                aria-pressed={selectedView().source === view.source ? "true" : "false"}
                onClick={() => setSelectedView(view)}
              >
                {view.label}
              </button>
            )}
          </For>
        </div>
        <p aria-live="polite">{selectedView().caption}</p>
      </figcaption>
    </figure>
  );
};
