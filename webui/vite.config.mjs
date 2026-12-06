import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createViteConfig } from '@gojona/config';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const kitRoot = process.env.GOJONA_KIT_ROOT ? path.resolve(process.env.GOJONA_KIT_ROOT) : undefined;

export default createViteConfig({
  outDir: path.resolve(__dirname, '../out/stage/plugins/strata.manager/web'),
  port: 5178,
  ...(kitRoot ? { kitRoot } : {}),
  surface: 'native-glass',
  server: {
    fs: {
      allow: [__dirname],
    },
  },
});
