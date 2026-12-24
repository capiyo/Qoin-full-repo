import { copyFile, mkdir, readFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const canonicalIcon = join(repositoryRoot, "frontend", "assets", "qoin.png");

const signature = await readFile(canonicalIcon);
if (
  signature.length < 8 ||
  !signature.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
) {
  throw new Error("The canonical Qoin icon is missing or is not a valid PNG: frontend/assets/qoin.png");
}

const destinations = [
  join(repositoryRoot, "frontend", "apps", "web", "public", "qoin.png"),
  join(repositoryRoot, "frontend", "apps", "mobile", "assets", "qoin.png"),
];

for (const destination of destinations) {
  await mkdir(dirname(destination), { recursive: true });
  await copyFile(canonicalIcon, destination);
  const copied = await readFile(destination);
  if (!copied.equals(signature)) {
    throw new Error(`Qoin icon copy failed verification: ${destination}`);
  }
  console.log(`Synchronized canonical Qoin icon: ${destination}`);
}
