import { keyTable, NOW, AUTHORITY, USER, SPACE, REV, save } from './lib.mjs'
save('keys', 'The fixed keys, names and time the other files use.', { now: NOW, authority: AUTHORITY, user: USER, space: SPACE, rev: REV, keys: keyTable })
