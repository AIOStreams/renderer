# AIOStreams renderer

Shows a web app without a browser. Its scripts run in V8 against a DOM written for this, its CSS and layout go through [Blitz](https://github.com/DioxusLabs/blitz), which is made of Servo's Stylo, Taffy and Parley, and OpenGL ES 3 draws the result.

It is made for the Android TV app of [AIOStreams](https://github.com/Viren070/AIOStreams), whose web app the system's WebView otherwise shows. Cheap TVs have slow processors and little memory, and a WebView spends much of both on things this one app never uses. It isn't a general browser: it runs one page, from files the app ships, and has the parts of the web platform that page needs.

- [In an Android app](#in-an-android-app)
- [What a page can use](#what-a-page-can-use)
- [How it works](#how-it-works)
- [Building](#building)
- [Releases](#releases)
- [Licence](#licence)

## In an Android app

`RendererView` is a view like any other. It needs Android 7 and OpenGL ES 3, which `RendererView.isSupported` checks.

```kotlin
val view = RendererView(context)
view.start(
    WebPage(
        folder = "web", // assets/web/index.html and what it loads
        address = "https://app.example/index.html",
        userAgent = "Example/1.0",
        port = "appPort",
        startScript = "window.isTv = true",
    ),
    object : RendererView.Listener {
        override fun onMessage(message: String) = handle(message)
        override fun onLink(url: String) = open(url)
        override fun onFailed(reason: String) = showWebViewInstead()
    },
)
```

The page and the app talk as they would through a WebView's message listener: the page calls `window.appPort.postMessage(text)` and sets `window.appPort.onmessage`, the app calls `view.send(text)` and hears `onMessage`. `startScript` runs before the page's own scripts.

The page is drawn over the window, and whatever it leaves clear shows the window beneath, such as a video. `view.cut` leaves a hole in a page that isn't clear there.

Keys from a remote or a keyboard go to the page, apart from Back, volume and the media keys. Text fields open the system's keyboard. There is no touch input.

## What a page can use

Most of what a React app built for current browsers calls: the DOM with events, focus, selectors and mutation, resize and intersection observers, `fetch`, WebSockets, `localStorage`, a simple IndexedDB, hash routing, timers, animations, `element.animate`, pictures, inline SVG, and a 2D canvas for reading and writing pixels. CSS is as complete as Blitz has it.

What it lacks:

- Blend modes, conic gradients, and filters other than blurs, shadows and those that change how strong colours are
- Opacity for a group as a whole: each thing in it is see-through by itself, so what lies under another shows through
- Workers, modules, WebAssembly, frames, and audio or video elements
- File pickers, touch, text selection and accessibility

`console` messages and errors go to the log.

## How it works

One thread runs the page. It takes messages, runs due tasks for a few milliseconds at a time, and makes a frame when the page has asked for one or changed something: animation callbacks, then styles and layout, then a recording of what to draw. Every piece of the page's code runs in a call of its own, between which the engine runs its promises. Requests, sockets, saved data and picture decoding have threads of their own and post their answers to the page's.

Another thread draws the last recording, and draws it again for every refresh of the screen while something in it moves. Where elements go and how they fade, by style sheets or `element.animate`, is worked out ahead and recorded with them, so a page that is busy doesn't hold them up. Whatever else is animated, such as a colour, has the page make every frame.

The page's tree is kept twice. `dom/` has the nodes scripts see, and each node in the document has a copy, by number, that Blitz lays out. Changes go straight to the copy. Reading a size brings the layout up to date and answers through a shared array of numbers, as making an object for each answer would cost more than the answer.

Pictures never enter JavaScript. The page has their names and sizes, and one is decoded when it is first drawn, at the size it is drawn at.

Everything becomes quads in a few draw calls, with rounded corners, borders, shadows, clips and fading edges computed in the shader. What covers much of the screen gets a program with only what it needs. Slow TVs have the least bandwidth for offscreen buffers, so only two things use them: what shows through an element with a `backdrop-filter`, and masks that are more than a gradient. Both are drawn before the screen is, and kept for as long as nothing in them changes.

| Folder | What it holds |
| --- | --- |
| `dom/` | The DOM and window, in TypeScript |
| `crates/browser` | The page's thread, and what its scripts can ask for natively |
| `crates/document` | The page as Blitz sees it: edits, selectors, styles and positions |
| `crates/paint` | Drawing with OpenGL ES, and the textures for glyphs, gradients and pictures |
| `crates/script` | The interface to the JavaScript engine |
| `crates/android`, `android/` | The Android library, in Rust and Kotlin |
| `v8/` | V8's version, its build and `script.h` for it |
| `patches/` | Changes to Blitz, AnyRender, Stylo and zune-jpeg that aren't in them yet |

## Building

It takes [Rust](https://rustup.rs) with the Android targets, Node 22 or later, the Android SDK with platform 37.2 and an NDK, and JDK 17 or later.

```sh
rustup target add aarch64-linux-android thumbv7neon-linux-androideabi x86_64-linux-android
npm install --prefix dom
node scripts/sources.mjs      # fetches Blitz, AnyRender, Stylo and zune-jpeg and applies the patches
node scripts/android.mjs      # the native libraries, for all processors or those it is given
cd android && ./gradlew assembleRelease
```

`scripts/android.mjs` needs V8 in `v8/prebuilt`, unpacked from the release named after `v8/version.txt`:

```sh
gh release download "v8-$(cat v8/version.txt)" -p libscript-android.tar.gz -O - | tar -xz -C v8/prebuilt
```

`v8/build.sh` builds it instead, on Linux, with about 12 GB of disk and an hour or more for each processor.

With `--inspect`, the app evaluates any script sent to port 21480 on the device and answers with the result. Such a build is never for release.

```sh
adb forward tcp:21480 tcp:21480
printf 'document.activeElement.outerHTML\0' | nc localhost 21480
```

## Releases

A tag `v*` builds `renderer.aar` and publishes it with a `SHA256SUMS`. For a new V8, change `v8/version.txt`, run the V8 workflow, which publishes `v8-<version>`, and put its hash in `v8/SHA256SUMS`.

## Licence

AGPL-3.0-only. The library contains V8 (BSD-3-Clause), Blitz and AnyRender (MIT or Apache-2.0) and Stylo (MPL-2.0), among others.
