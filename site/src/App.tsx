import { Headline } from "./components/Headline";
import { Screenshot } from "./components/Screenshot";
import { Starfield } from "./components/Starfield";
import { APP_VERSION, DOWNLOAD_URL, IS_DOWNLOAD_AVAILABLE, MINIMUM_MACOS_VERSION } from "./config";

const Download = () => (
  <div class="download">
    {IS_DOWNLOAD_AVAILABLE ? (
      <>
        <a
          class="button"
          href={DOWNLOAD_URL}
          download={`Stargaze-${APP_VERSION}.dmg`}
          aria-describedby="requirements"
        >
          Download for free
          <span aria-hidden="true">↓</span>
        </a>
        <p id="requirements" class="meta">
          Version {APP_VERSION} · Apple silicon · macOS {MINIMUM_MACOS_VERSION} or later
        </p>
      </>
    ) : (
      <>
        <p>The Mac download is currently unavailable.</p>
        <p class="meta">Requires macOS {MINIMUM_MACOS_VERSION} or later on Apple silicon.</p>
      </>
    )}
  </div>
);

export const App = () => (
  <div class="page" id="top">
    <Starfield />
    <header class="navigation">
      <a class="brand" href="#top">
        <img src={`${import.meta.env.BASE_URL}icon.png`} alt="" width="34" height="34" />
        Stargaze
      </a>
      <a class="preview-link" href="#sky">
        View screenshots
      </a>
    </header>
    <main>
      <section class="intro">
        <Headline level="h1" lines={["A planetarium", "for your Mac."]} />
        <p class="subtitle">
          See the stars and planets above you right now, or wind the clock back to the night you were born.
        </p>
        <Download />
      </section>
      <Screenshot />
    </main>
    <footer>
      <div class="company">
        <span>© 2026 Maksimir software lab d.o.o.</span>
        <nav aria-label="Company and project">
          <a href="/imprint">Imprint</a>
          <a href="/privacy">Privacy</a>
          <a href="https://github.com/maksimir-software-lab/stargaze">GitHub</a>
        </nav>
      </div>
      <span class="credits">
        Stars from HYG and ESA Gaia DR3 · Deep sky from OpenNGC · Milky Way from ESA/Gaia/DPAC · Satellites from
        CelesTrak · Maps © OpenStreetMap contributors
      </span>
    </footer>
  </div>
);
