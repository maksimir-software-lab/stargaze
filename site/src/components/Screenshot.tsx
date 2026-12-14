import { createSignal, For } from "solid-js";

const SKY = { image: "sky", label: "Milky Way", alt: "The Milky Way above the mountains around Sarajevo at dusk" };

const VIEWS = [
  SKY,
  { image: "moon", label: "Moon", alt: "The sunlit portion of the Moon seen from Earth" },
  { image: "orion", label: "Orion Nebula", alt: "The Orion Nebula and the stars at its center" },
  { image: "saturn", label: "Saturn", alt: "Saturn and its rings" },
  { image: "andromeda", label: "Andromeda", alt: "The Andromeda Galaxy and its two smaller companions" },
  { image: "pleiades", label: "Pleiades", alt: "The bright stars of the Pleiades cluster" },
  { image: "whirlpool", label: "Whirlpool Galaxy", alt: "The Whirlpool Galaxy and its smaller neighbor" },
  { image: "jupiter", label: "Jupiter", alt: "The cloud bands on Jupiter" },
  { image: "ring", label: "Ring Nebula", alt: "The glowing oval of the Ring Nebula" },
  { image: "lagoon", label: "Lagoon Nebula", alt: "The Lagoon and Trifid nebulae in Sagittarius" },
  { image: "crab", label: "Crab Nebula", alt: "The filaments of the Crab Nebula" },
  { image: "sombrero", label: "Sombrero Galaxy", alt: "The dark dust lane across the Sombrero Galaxy" },
  { image: "triangulum", label: "Triangulum Galaxy", alt: "The spiral arms of the Triangulum Galaxy" },
  { image: "catseye", label: "Cat’s Eye Nebula", alt: "Nested shells of gas in the Cat’s Eye Nebula" },
  { image: "trifid", label: "Trifid Nebula", alt: "The Trifid Nebula and its branching dust lanes" },
];

const IMAGE_WIDTHS_IN_PX = [448, 640, 832, 1_024, 1_280];
const getImageUrl = (image: string, widthInPx: number) =>
  `${import.meta.env.BASE_URL}shots/${image}-${widthInPx}.webp`;

const SWIPE_THRESHOLD_IN_PX = 44;

const getAdjacentView = (view: typeof SKY, direction: -1 | 1) =>
  VIEWS.at((VIEWS.indexOf(view) + direction + VIEWS.length) % VIEWS.length) ?? SKY;

const ROTATION_BY_DIRECTION = {
  previous: "rotate(180 8 8)",
  next: "",
  down: "rotate(90 8 8)",
};

const Chevron = (props: { direction: keyof typeof ROTATION_BY_DIRECTION }) => (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M6 3.5 10.5 8 6 12.5"
      transform={ROTATION_BY_DIRECTION[props.direction]}
      stroke="currentColor"
      stroke-width="1.6"
      stroke-linecap="round"
      stroke-linejoin="round"
    />
  </svg>
);

export const Screenshot = () => {
  const [selectedView, setSelectedView] = createSignal(SKY);
  const [maybeTouchStart, setTouchStart] = createSignal<Touch>();

  return (
    <figure id="sky" class="screenshots" aria-label="Stargaze screenshots">
      <img
        sizes="(max-width: 400px) calc(100vw - 40px), (max-width: 880px) 90vw, (max-width: 1600px) 51.6vw, 826px"
        srcset={IMAGE_WIDTHS_IN_PX.map((widthInPx) =>
          `${getImageUrl(selectedView().image, widthInPx)} ${widthInPx}w`
        ).join(", ")}
        src={getImageUrl(selectedView().image, 832)}
        alt={selectedView().alt}
        width="1280"
        height="820"
        draggable={false}
        onTouchStart={(event) => {
          setTouchStart(event.touches.length === 1 ? event.touches.item(0) ?? undefined : undefined);
        }}
        onTouchCancel={() => setTouchStart(undefined)}
        onTouchEnd={(event) => {
          const maybeStart = maybeTouchStart();
          const maybeEnd = event.changedTouches.item(0);
          setTouchStart(undefined);

          if (!maybeStart || !maybeEnd) {
            return;
          }

          const distanceInPx = maybeStart.clientX - maybeEnd.clientX;

          if (Math.abs(distanceInPx) > Math.max(SWIPE_THRESHOLD_IN_PX, Math.abs(maybeStart.clientY - maybeEnd.clientY))) {
            setSelectedView(getAdjacentView(selectedView(), distanceInPx > 0 ? 1 : -1));
          }
        }}
      />
      <figcaption class="view-picker">
        <button type="button" aria-label="Previous object" onClick={() => setSelectedView(getAdjacentView(selectedView(), -1))}>
          <Chevron direction="previous" />
        </button>
        <label class="object-picker">
          <span aria-live="polite">{selectedView().label}</span>
          <Chevron direction="down" />
          <select
            aria-label="Choose a sky object"
            value={selectedView().image}
            onChange={(event) => {
              setSelectedView(VIEWS.at(event.currentTarget.selectedIndex) ?? SKY);
            }}
          >
            <For each={VIEWS}>
              {(view) => <option value={view.image}>{view.label}</option>}
            </For>
          </select>
        </label>
        <button type="button" aria-label="Next object" onClick={() => setSelectedView(getAdjacentView(selectedView(), 1))}>
          <Chevron direction="next" />
        </button>
      </figcaption>
    </figure>
  );
};
