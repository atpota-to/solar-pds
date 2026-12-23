// The dictionary parser and serializer alone. `rfc` says what RFC 9651 has it do, where that is not the same.
import { parseDictionary, serializeDictionary } from 'structured-headers'
import { save, verdict } from './lib.mjs'
const cases = []
async function c(input, rfc) {
  const v = await verdict(() => serializeDictionary(parseDictionary(input)))
  const out = { input, ...v }
  if (v.accepted) { out.canonical = v.value; delete out.value }
  if (rfc !== undefined) out.rfc9651 = rfc
  cases.push(out)
}
for (const i of ['', '   ', 'a', 'a=1', 'a=1,b=2', 'a=1 , b=2', 'a=1\t,\tb=2', 'a=1,   b', ' a=1 ', 'a=1\t', 'a=?1', 'a=?0', 'a;x', 'a=?1;x=?1;y=?0', 'a=1;x;y=2', 'a=1; x;  y=2',
  'a=1, b=2, a=3', 'a=1;x=1;y=2;x=3', '*a=1', 'a_-.*9=1', 'a=()', 'a=(  )', 'a=("x")', 'a=( "x"  "y" );z', 'a=("x";p=1 y;q);z=:YQ==:', 'a=-0', 'a=007', 'a=-15', 'a=999999999999999', 'a=-999999999999999',
  'a=1.5', 'a=1.50', 'a=01.250', 'a=0.001', 'a=999999999999.999', 'a=tok', 'a=*t:/k!#$%&\'*+-.^_`|~', 'a="q\\"b\\\\"', 'a=""', 'a=::', 'a=:YQ==:', 'a="~ !"']) await c(i)
await c('a=1.0', 'canonical a=1.0'); await c('a=-0.0', 'canonical a=-0.0 or 0.0'); await c('a=100.000', 'canonical a=100.0')
await c('a=:YQ:', 'may be accepted; canonical a=:YQ==:'); await c('a=:YR==:', 'may be accepted; canonical a=:YQ==:')
await c('a=@1659578233', 'a date, accepted'); await c('a=%"f%c3%bc"', 'a display string, accepted')
await c('a=:Y:', 'refused: not base64'); await c('a=:=:', 'refused: not base64'); await c('a=:YQ==YQ==:', 'refused: not base64')
for (const i of ['\ta=1', '\ta', 'a=1,', 'a=1, ', ',a=1', 'a=1,,b=2', 'A=1', 'aB=1', '1a=1', '-a=1', 'a =1', 'a= 1', 'a=', 'a=1 b=2', 'a=1;', 'a=1;X=1', 'a=1 ;x', 'a=1;\tx', 'a=1;x= 2', 'a=(', 'a=("x"', 'a=("x""y")', 'a=("x"\t"y")', 'a=("x","y")', 'a=(("x"))', 'a=1000000000000000', 'a=1234567890123.1', 'a=1.', 'a=1.1234', 'a=.5', 'a=-', 'a=--1', 'a=+1', 'a=1e3',
  'a="x', 'a="\\x"', 'a="\\', 'a="é"', 'a="\t"', 'a="\u007f"', 'a=\'x\'', 'a=:YQ==', 'a=:Y Q=:', 'a=:-_8=:', 'a=?2', 'a=?', 'a=?true', 'a=é', 'é=1', 'a=1\n', 'a=1\r\n', 'a=[1]', 'a=1;x=()', '"a"=1', '=1', 'a==1', 'a=1\u0000']) await c(i)
save('structured-fields', 'structured-headers 1.0.1 parseDictionary, then serializeDictionary. A field that is not there is not the same as an empty one: that is for the caller.', { cases })
