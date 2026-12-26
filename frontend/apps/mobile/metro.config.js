const path = require("path");
const { getDefaultConfig } = require("expo/metro-config");

const projectRoot = __dirname;
const workspaceRoot = path.resolve(projectRoot, "../../..");
const virtualStoreDir =
  process.env.npm_config_virtual_store_dir || "D:\\QoinDeps";

const config = getDefaultConfig(projectRoot);

// pnpm's virtual store is outside the repository. Metro must watch the real
// junction targets and explicitly follow pnpm's Windows directory junctions.
config.watchFolders = Array.from(
  new Set([...(config.watchFolders || []), workspaceRoot, virtualStoreDir])
);
config.resolver = {
  ...config.resolver,
  unstable_enableSymlinks: true,
  nodeModulesPaths: [
    path.join(projectRoot, "node_modules"),
    path.join(workspaceRoot, "node_modules"),
  ],
  extraNodeModules: {
    ...(config.resolver.extraNodeModules || {}),
    "@babel/runtime": path.dirname(
      require.resolve("@babel/runtime/package.json", { paths: [projectRoot] })
    ),
  },
};

module.exports = config;
