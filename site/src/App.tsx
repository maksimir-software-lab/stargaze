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
          aria-describedby="requirements install"
        >
          Download for Mac
          <span aria-hidden="true">↓</span>
        </a>
        <p id="requirements" class="meta">
          Free · Version {APP_VERSION} · macOS {MINIMUM_MACOS_VERSION}+ on Apple silicon
        </p>
        <p id="install">
          Open the .dmg file and drag Stargaze into your Applications folder.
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
        <Headline level="h1" lines={["What’s in the", "sky tonight?"]} />
        <p class="subtitle">
          Stargaze shows you the view from where you are. Find out if that bright spot is Venus or skip ahead to watch the Moon rise.
        </p>
        <Download />
      </section>
      <Screenshot />
    </main>
    <footer>
      <span>
        © 2026 Nico Möhn · <a href="https://github.com/maksimir-software-lab/stargaze">GitHub</a> · <a href="/privacy">Privacy</a>
      </span>
      <span class="credits">
        Stars from HYG and ESA Gaia DR3 · Deep sky from OpenNGC · Milky Way from ESA/Gaia/DPAC · Satellites from
        CelesTrak · Maps © OpenStreetMap contributors
      </span>
    </footer>
  </div>
);
