import { For } from "solid-js";

import { Headline } from "./components/Headline";
import { Reveal } from "./components/Reveal";
import { Ridges } from "./components/Ridges";
import { Screenshot } from "./components/Screenshot";
import { Starfield } from "./components/Starfield";
import { DOWNLOAD_URL, MINIMUM_MACOS_VERSION } from "./config";

const SCREENSHOT_WIDTH_PX = 1_280;
const SCREENSHOT_HEIGHT_PX = 820;
const ORBIT_WIDTH_PX = 1_040;
const ORBIT_HEIGHT_PX = 800;

const GESTURES = [
  { word: "Drag", caption: "to look around" },
  { word: "Scroll", caption: "to zoom in" },
  { word: "Click", caption: "to identify" },
] as const;

const DETAILS = [
  {
    title: "Native and fast",
    text: "Drawn with Metal at your display's refresh rate, then gets out of the way.",
  },
  {
    title: "Your horizon",
    text: "Real elevation data raises the hills and mountains around you.",
  },
  {
    title: "Honest skies",
    text: "Light pollution washes out the Milky Way just where your city glows.",
  },
] as const;

const DownloadButton = (props: { label: string }) => (
  <a class="button button-primary" href={DOWNLOAD_URL} download>
    {props.label}
    <span class="button-hint" aria-hidden="true">
      ↓
    </span>
  </a>
);

const Navigation = () => (
  <header class="navigation">
    <a class="brand" href="#top" aria-label="Stargaze home">
      <img src="/icon.png" alt="" width="28" height="28" />
      <span>Stargaze</span>
    </a>
    <a class="button button-small" href={DOWNLOAD_URL} download>
      Download
    </a>
  </header>
);

const Hero = () => (
  <section class="hero" id="top">
    <Starfield />
    <Ridges />
    <div class="hero-content">
      <p class="eyebrow word" style={{ "--delay": "0s" }}>
        A planetarium for macOS
      </p>
      <Headline level="h1" lines={["The night sky,", "live."]} delayInSeconds={0.15} />
      <p class="subtitle word" style={{ "--delay": "0.7s" }}>
        Every star, planet and satellite above you, right now.
      </p>
      <div class="actions word" style={{ "--delay": "0.85s" }}>
        <DownloadButton label="Download for Mac" />
        <a class="button button-quiet" href="#sky">
          See it
        </a>
      </div>
    </div>
  </section>
);

const Feature = (props: {
  id?: string;
  lines: string[];
  text: string;
  source: string;
  alt: string;
  width: number;
  height: number;
  isFramed?: boolean;
}) => (
  <section class="feature" id={props.id}>
    <Reveal class="feature-copy">
      <Headline lines={props.lines} />
      <p class="subtitle word" style={{ "--delay": "0.35s" }}>
        {props.text}
      </p>
    </Reveal>
    <Reveal class="feature-media">
      <Screenshot
        source={props.source}
        alt={props.alt}
        width={props.width}
        height={props.height}
        isFramed={props.isFramed}
      />
    </Reveal>
  </section>
);

const Gestures = () => (
  <section class="gestures">
    <Reveal>
      <Headline lines={["Three gestures."]} />
      <div class="gesture-row">
        <For each={GESTURES}>
          {(gesture, index) => (
            <div class="gesture word" style={{ "--delay": `${0.25 + index() * 0.12}s` }}>
              <span class="gesture-word">{gesture.word}</span>
              <span class="gesture-caption">{gesture.caption}</span>
            </div>
          )}
        </For>
      </div>
    </Reveal>
  </section>
);

const Details = () => (
  <section class="details">
    <Reveal class="detail-grid">
      <For each={DETAILS}>
        {(detail, index) => (
          <div class="detail word" style={{ "--delay": `${index() * 0.1}s` }}>
            <h3>{detail.title}</h3>
            <p>{detail.text}</p>
          </div>
        )}
      </For>
    </Reveal>
  </section>
);

const Closing = () => (
  <section class="closing">
    <Starfield />
    <Reveal class="closing-content">
      <Headline lines={["Look up."]} />
      <div class="actions word" style={{ "--delay": "0.3s" }}>
        <DownloadButton label="Download for Mac" />
      </div>
      <p class="meta word" style={{ "--delay": "0.45s" }}>
        Free · macOS {MINIMUM_MACOS_VERSION} or later · Apple silicon
      </p>
    </Reveal>
  </section>
);

const Footer = () => (
  <footer class="footer">
    <span>© 2026 Nico Möhn</span>
    <span class="footer-credits">
      Stars from HYG and ESA Gaia DR3 · Deep sky from OpenNGC · Milky Way from ESA/Gaia/DPAC · Satellites from
      CelesTrak · Maps © OpenStreetMap contributors
    </span>
  </footer>
);

export const App = () => (
  <>
    <Navigation />
    <main>
      <Hero />
      <section class="showcase" id="sky">
        <Reveal>
          <Screenshot
            source="/shots/sky.jpg"
            alt="Stargaze showing the Milky Way rising over the mountains around Sarajevo at dusk"
            width={SCREENSHOT_WIDTH_PX}
            height={SCREENSHOT_HEIGHT_PX}
          />
        </Reveal>
      </section>
      <Feature
        lines={["Deep sky,", "up close."]}
        text="Zoom into real photographs of galaxies and nebulae, placed exactly where they are."
        source="/shots/andromeda.jpg"
        alt="The Andromeda Galaxy in Stargaze, with its details panel"
        width={SCREENSHOT_WIDTH_PX}
        height={SCREENSHOT_HEIGHT_PX}
      />
      <Feature
        lines={["Everything in orbit,", "one key away."]}
        text="Follow every active satellite, its passes over you and its path around Earth."
        source="/shots/orbit.jpg"
        alt="Earth surrounded by thousands of satellites, with one orbit highlighted"
        width={ORBIT_WIDTH_PX}
        height={ORBIT_HEIGHT_PX}
        isFramed={false}
      />
      <Gestures />
      <Details />
      <Closing />
    </main>
    <Footer />
  </>
);
