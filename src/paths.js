const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

// The folder from before the rename is used while it is the only one on disk
// (see scripts/migrate-data-dir.ps1), the newest name first.
const names = ['.umbr', '.tayson', '.claude-cockpit', '.claude-multi-cockpit'];
const found = names.find((name) => fs.existsSync(path.join(os.homedir(), name)));
const root = process.env.UMBR_DATA_DIR || process.env.CPIT_DATA_DIR || path.join(os.homedir(), found || names[0]);

module.exports = {
  root,
  profilesFile: path.join(root, 'profiles.json'),
  profilesDir: path.join(root, 'profiles'),
  profileDir(name) {
    return path.join(root, 'profiles', name);
  },
};
