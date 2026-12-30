// The browser storage behind Sheath's web filesystem: OPFS for the app's own KDL files, and the
// File System Access API for folders the user shares with the tab.

let roots = new Map();
let nextId = 1;

// Grant operations run one at a time in the order the app asked for them, so a listing
// requested after a write sees the write's result instead of racing it.
let queue = Promise.resolve();

function enqueue(task) {
    const run = queue.then(task);
    queue = run.catch(() => {});
    return run;
}

// OPFS saves and removals run in order too, so a rename's forget-then-save never lets the
// removal land after the save it was meant to precede.
let opfsQueue = Promise.resolve();

function enqueueOpfs(task) {
    const run = opfsQueue.then(task);
    opfsQueue = run.catch(() => {});
    return run;
}

async function opfs() {
    return navigator.storage.getDirectory();
}

export async function loadFiles(names) {
    let root;
    try {
        root = await opfs();
    } catch {
        return names.map(() => null);
    }
    const out = [];
    for (const name of names) {
        try {
            const file = await (await root.getFileHandle(name)).getFile();
            out.push(await file.text());
        } catch {
            out.push(null);
        }
    }
    return out;
}

// Writes a file handle's contents and aborts the stream when a write fails, so the temporary
// file is dropped instead of left open behind the error.
async function writeFile(handle, data) {
    const writable = await handle.createWritable();
    try {
        await writable.write(data);
        await writable.close();
    } catch (error) {
        await writable.abort().catch(() => {});
        throw error;
    }
}

export function saveFile(name, text, cb) {
    enqueueOpfs(async () => {
        const root = await opfs();
        const handle = await root.getFileHandle(name, { create: true });
        await writeFile(handle, text);
    })
        .then(() => cb?.(""))
        .catch((error) => {
            console.warn("sheath: could not save", name, error);
            cb?.(String(error));
        });
}

export function removeFile(name, cb) {
    enqueueOpfs(() => opfs().then((root) => root.removeEntry(name)))
        .then(() => cb?.(""))
        .catch((error) => {
            // Forgetting a file OPFS never kept is not a failure worth showing.
            if (error?.name === "NotFoundError") cb?.("");
            else cb?.(String(error));
        });
}

// Text files small enough for the inspector's preview, read while the folder is listed.
const TEXT = /\.(txt|md|markdown|rs|toml|json|kdl|js|mjs|ts|css|html|sh|py|c|h|cpp|yml|yaml|log|csv)$/i;
const PREVIEW_LIMIT = 24 * 1024;

export function pickFolder(cb) {
    if (!window.showDirectoryPicker) {
        cb(JSON.stringify({ error: "This browser has no folder picker; try Chrome or Edge." }));
        return;
    }
    window
        .showDirectoryPicker({ mode: "readwrite" })
        .then((handle) => {
            const id = nextId++;
            roots.set(id, handle);
            cb(JSON.stringify({ id, name: handle.name }));
        })
        .catch((error) => {
            // Closing the picker is not a failure; stay quiet so no error toast shows.
            if (error?.name === "AbortError") return;
            cb(JSON.stringify({ error: String(error) }));
        });
}

export function listFolder(id, path, cb) {
    enqueue(async () => {
        let dir = roots.get(id);
        if (!dir) throw new Error("that folder is not open in this tab any more");
        for (const part of path.split("/").filter(Boolean)) dir = await dir.getDirectoryHandle(part);
        const out = [];
        for await (const entry of dir.values()) {
            if (entry.kind === "directory") {
                out.push({ name: entry.name, dir: true, size: 0, modified: 0, text: null });
                continue;
            }
            let file;
            try {
                file = await entry.getFile();
            } catch (error) {
                // Only a file that disappeared from the folder during the walk is skipped, so
                // the listing stays complete without it. Any other read failure fails the whole
                // listing instead of hiding an existing file from it.
                if (error?.name === "NotFoundError") continue;
                throw error;
            }
            let text = null;
            if (file.size <= PREVIEW_LIMIT && TEXT.test(entry.name)) {
                text = await file.text().catch(() => null);
            }
            out.push({ name: entry.name, dir: false, size: file.size, modified: file.lastModified, text });
        }
        return JSON.stringify(out);
    }).then(
        (out) => cb(out),
        (error) => cb(JSON.stringify({ error: String(error) })),
    );
}

async function resolveDir(id, path) {
    let dir = roots.get(id);
    if (!dir) throw new Error("that folder is not open in this tab any more");
    for (const part of path.split("/").filter(Boolean)) dir = await dir.getDirectoryHandle(part);
    return dir;
}

async function locate(id, path) {
    const parts = path.split("/").filter(Boolean);
    const name = parts.pop();
    const dir = await resolveDir(id, parts.join("/"));
    return { dir, name };
}

async function handleAt(dir, name) {
    try {
        return await dir.getFileHandle(name);
    } catch {
        return await dir.getDirectoryHandle(name);
    }
}

async function copyHandle(source, destDir, name) {
    if (source.kind === "directory") {
        const dest = await destDir.getDirectoryHandle(name, { create: true });
        for await (const child of source.values()) await copyHandle(child, dest, child.name);
    } else {
        const dest = await destDir.getFileHandle(name, { create: true });
        await writeFile(dest, await (await source.getFile()).arrayBuffer());
    }
}

export function writeFolderFile(id, path, contents, cb) {
    enqueue(async () => {
        const { dir, name } = await locate(id, path);
        const handle = await dir.getFileHandle(name, { create: true });
        await writeFile(handle, contents);
    }).then(
        () => cb(""),
        (error) => cb(String(error)),
    );
}

export function createFolder(id, path, cb) {
    enqueue(async () => {
        const { dir, name } = await locate(id, path);
        await dir.createDirectory(name);
    }).then(
        () => cb(""),
        (error) => cb(String(error)),
    );
}

export function removeEntry(id, path, recursive, cb) {
    enqueue(async () => {
        const { dir, name } = await locate(id, path);
        await dir.removeEntry(name, { recursive });
    }).then(
        () => cb(""),
        (error) => cb(String(error)),
    );
}

export function moveEntry(id, from, to, cb) {
    enqueue(async () => {
        const source = await locate(id, from);
        const handle = await handleAt(source.dir, source.name);
        const target = await locate(id, to);
        const sameDir = from.split("/").slice(0, -1).join("/") === to.split("/").slice(0, -1).join("/");
        let moved = false;
        if (sameDir && typeof handle.move === "function") {
            try {
                await handle.move(target.name);
                moved = true;
            } catch {
                // Chromium exposes move() on File System Access handles but rejects it
                // outside OPFS; fall through to the copy-and-remove path.
            }
        }
        if (!moved) {
            await copyHandle(handle, target.dir, target.name);
            await source.dir.removeEntry(source.name, { recursive: true });
        }
    }).then(
        () => cb(""),
        (error) => cb(String(error)),
    );
}

export function copyEntry(id, from, to, cb) {
    enqueue(async () => {
        const source = await locate(id, from);
        const handle = await handleAt(source.dir, source.name);
        const target = await locate(id, to);
        await copyHandle(handle, target.dir, target.name);
    }).then(
        () => cb(""),
        (error) => cb(String(error)),
    );
}

// The browser's own decoders handle WebP, AVIF and whatever else it reads, and `from-image`
// turns the picture upright using its EXIF orientation. SVG is the exception: no browser decodes
// it to a bitmap, but one drawn into an <img> can be painted to a canvas, so that is the fallback.
// `done` releases whichever of the two the caller ends up using.
async function decodePicture(file, max) {
    for (const options of [{ imageOrientation: "from-image" }, undefined]) {
        try {
            const bitmap = await createImageBitmap(file, options);
            return {
                source: bitmap,
                width: bitmap.width,
                height: bitmap.height,
                done: () => bitmap.close?.(),
            };
        } catch {}
    }
    const url = URL.createObjectURL(file);
    try {
        const image = await new Promise((resolve, reject) => {
            const picture = new Image();
            picture.onload = () => resolve(picture);
            picture.onerror = () => reject(new Error("the browser could not decode that picture"));
            picture.src = url;
        });
        // An SVG without an intrinsic size loads at 0×0; draw it at the preview box instead.
        return {
            source: image,
            width: image.naturalWidth || max,
            height: image.naturalHeight || max,
            done: () => URL.revokeObjectURL(url),
        };
    } catch (error) {
        URL.revokeObjectURL(url);
        throw error;
    }
}

// Scales a decoded picture to `max` on its longest side, draws it to a 2D canvas and reads the
// pixels back as RGBA.
function raster(source, width, height, max) {
    const scale = Math.min(1, max / Math.max(width, height));
    const target = [Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))];
    const [w, h] = target;
    const canvas =
        typeof OffscreenCanvas === "function"
            ? new OffscreenCanvas(w, h)
            : Object.assign(document.createElement("canvas"), { width: w, height: h });
    const context = canvas.getContext("2d");
    context.drawImage(source, 0, 0, w, h);
    const pixels = context.getImageData(0, 0, w, h).data;
    return { width: w, height: h, data: pixels.buffer };
}

export function previewFile(id, path, max, cb) {
    (async () => {
        const parts = path.split("/").filter(Boolean);
        const name = parts.pop();
        let dir = roots.get(id);
        if (!dir) throw new Error("that folder is not open in this tab any more");
        for (const part of parts) dir = await dir.getDirectoryHandle(part);
        const file = await (await dir.getFileHandle(name)).getFile();
        const image = await decodePicture(file, max);
        let result;
        try {
            result = raster(image.source, image.width, image.height, max);
        } finally {
            image.done();
        }
        cb(result);
    })().catch((error) => cb({ error: String(error) }));
}

// The repositories behind the demo's Projects folders. Each tree is fetched once, when its folder
// is first opened, and a file's bytes only when the app reads one. `raw.githubusercontent.com`
// allows any origin and has no budget worth counting; the tree API allows 60 an hour per address,
// which one tab spends once per repository. The caller names the branch, since not every
// repository's default is `main`.

export function repoTree(repo, branch, cb) {
    (async () => {
        const response = await fetch(
            `https://api.github.com/repos/${repo}/git/trees/${branch}?recursive=1`,
            { headers: { Accept: "application/vnd.github+json" } },
        );
        if (!response.ok) throw new Error(`GitHub answered ${response.status} for the tree`);
        const { tree } = await response.json();
        const rows = tree
            .filter((entry) => entry.type === "blob" || entry.type === "tree")
            .map((entry) => ({
                path: entry.path,
                dir: entry.type === "tree",
                size: entry.size ?? 0,
            }));
        cb(JSON.stringify(rows));
    })().catch((error) => cb(JSON.stringify({ error: String(error) })));
}

export function repoFile(repo, branch, path, cb) {
    (async () => {
        const escaped = path.split("/").map(encodeURIComponent).join("/");
        const response = await fetch(`https://raw.githubusercontent.com/${repo}/${branch}/${escaped}`);
        if (!response.ok) throw new Error(`GitHub answered ${response.status} for ${path}`);
        cb(await response.arrayBuffer());
    })().catch(() => cb(null));
}

export function readFolderFile(id, path, cb) {
    enqueue(async () => {
        const parts = path.split("/").filter(Boolean);
        const name = parts.pop();
        let dir = roots.get(id);
        if (!dir) throw new Error("that folder is not open in this tab any more");
        for (const part of parts) dir = await dir.getDirectoryHandle(part);
        const file = await (await dir.getFileHandle(name)).getFile();
        return file.arrayBuffer();
    }).then(
        (bytes) => cb(bytes),
        (error) => {
            console.warn("sheath: could not read", path, error);
            cb(null);
        },
    );
}
