// Compares the reference PDS's compiled record schemas (@atproto/pds 0.6.1,
// what it validates with) with the lexicon documents in
// crates/lexicon/src/lexicons.txt (what Solar PDS validates with), field by
// field, after reducing both to the same shape.
//
//   node compare-lexicons.mjs <worktree>
import fs from 'node:fs'
import path from 'node:path'

const root = process.argv[2]
const pds = path.join(root, 'tests/oracles/reference-pds/node_modules/@atproto/pds/dist')
const lexSchemaPath = path.join(root, 'tests/oracles/reference-pds/node_modules/@atproto/lex-schema/dist/index.js')
const l = await import(lexSchemaPath)
const lexicons = await import(path.join(pds, 'lexicons/index.js'))

// The documents Solar holds.
const docs = {}
for (const line of fs.readFileSync(path.join(root, 'crates/lexicon/src/lexicons.txt'), 'utf8').split('\n')) {
  if (!line || line.startsWith('#')) continue
  const [id, json] = line.split('\t')
  docs[id] = JSON.parse(json)
}

// Reduces a compiled schema to a canonical description. Refs become their
// $type, with no recursion into them (each definition is compared on its own).
const seen = new Map()
function describe(s, depth = 0) {
  const t = s.type
  switch (t) {
    case 'optional': return { optional: describe(s.validator, depth) }
    case 'withDefault': return { default: s.defaultValue, of: describe(s.validator, depth) }
    case 'nullable': return { nullable: describe(s.validator, depth) }
    case 'string': return { type: 'string', ...pick(s.options, ['format', 'maxLength', 'minLength', 'maxGraphemes', 'minGraphemes']) }
    case 'integer': return { type: 'integer', ...pick(s.options, ['minimum', 'maximum']) }
    case 'boolean': return { type: 'boolean' }
    case 'bytes': return { type: 'bytes', ...pick(s.options, ['minLength', 'maxLength']) }
    case 'cid': return { type: 'cid-link' }
    case 'blob': return { type: 'blob', ...pick(s.options, ['accept', 'maxSize']) }
    case 'array': return { type: 'array', items: describe(s.validator, depth), ...pick(s.options, ['minLength', 'maxLength']) }
    case 'object': {
      const props = {}
      const required = []
      for (const [k, v] of Object.entries(s.shape)) {
        let d = describe(v, depth)
        if (d.optional) d = d.optional
        else required.push(k)
        props[k] = d
      }
      return { type: 'object', required: required.sort(), properties: props }
    }
    case 'typedObject': return { typedObject: s.$type, schema: describe(s.schema, depth) }
    case 'ref': return { ref: refName(s.validator) }
    case 'typedRef': return { typedRef: s.$type }
    case 'typedUnion': return { type: 'union', refs: s.validators.map((v) => v.$type).sort(), closed: !!s.closed }
    case 'token': return { token: s.value }
    case 'literal': return { const: s.value }
    case 'enum': return { enum: s.values }
    case 'lexMap': return { type: 'unknown' }
    case 'unknown': return { type: 'any' }
    default: return { other: t }
  }
}
function refName(v) {
  if (v.type === 'typedObject') return v.$type
  if (v.type === 'token') return `token ${v.value}`
  for (const [name, def] of allDefs) if (def === v) return name
  return `anonymous ${v.type}`
}
function pick(o, keys) {
  const r = {}
  for (const k of keys) if (o && o[k] != null) r[k] = o[k]
  return r
}

// Every definition of the compiled lexicons, by full name.
const allDefs = new Map()
function collect(ns, prefix) {
  for (const [k, v] of Object.entries(ns)) {
    if (k.startsWith('$') || v == null || typeof v !== 'object') continue
    if (v instanceof l.Schema) {
      const nsid = ns.$nsid
      if (nsid) allDefs.set(k === 'main' ? nsid : `${nsid}#${k}`, v)
    } else if (Object.getPrototypeOf(v) === Object.prototype || Object.getPrototypeOf(v) === null) {
      collect(v, `${prefix}.${k}`)
    }
  }
}
collect(lexicons, '')

// The same for a document's definition.
function describeDoc(d, docId) {
  const full = (r) => {
    const plain = r.startsWith('#') ? `${docId}${r}` : r
    return plain.endsWith('#main') ? plain.slice(0, -5) : plain
  }
  switch (d.type) {
    case 'string': {
      const r = { type: 'string', ...pick(d, ['format', 'maxLength', 'minLength', 'maxGraphemes', 'minGraphemes']) }
      if (d.const !== undefined) return { const: d.const }
      if (d.enum) return { enum: d.enum }
      return r
    }
    case 'integer':
      if (d.const !== undefined) return { const: d.const }
      if (d.enum) return { enum: d.enum }
      return { type: 'integer', ...pick(d, ['minimum', 'maximum']) }
    case 'boolean':
      if (d.const !== undefined) return { const: d.const }
      return { type: 'boolean' }
    case 'bytes': return { type: 'bytes', ...pick(d, ['minLength', 'maxLength']) }
    case 'cid-link': return { type: 'cid-link' }
    case 'blob': return { type: 'blob', ...pick(d, ['accept', 'maxSize']) }
    case 'array': return { type: 'array', items: describeDoc(d.items, docId), ...pick(d, ['minLength', 'maxLength']) }
    case 'object': {
      const props = {}
      for (const [k, v] of Object.entries(d.properties ?? {})) {
        let p = describeDoc(v, docId)
        if ((d.nullable ?? []).includes(k)) p = { nullable: p }
        if (v.default !== undefined) p = { default: v.default, of: p }
        props[k] = p
      }
      return { type: 'object', required: [...(d.required ?? [])].sort(), properties: props }
    }
    case 'ref': return { ref: full(d.ref) }
    case 'union': return { type: 'union', refs: d.refs.map(full).sort(), closed: !!d.closed }
    case 'unknown': return { type: 'unknown' }
    case 'token': return { token: docId }
    default: return { other: d.type }
  }
}

const canon = (x) => JSON.stringify(x, (k, v) => (v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort()) : v))

let differences = 0
const names = new Set([...allDefs.keys()].filter((n) => {
  const id = n.split('#')[0]
  return docs[id] && (docs[id].defs[n.split('#')[1] ?? 'main'])
}))
for (const name of [...names].sort()) {
  const [id, def = 'main'] = name.split('#')
  const docDef = docs[id].defs[def]
  const compiled = allDefs.get(name)
  let c = describe(compiled)
  if (c.typedObject) c = c.schema
  if (compiled.type === 'record') c = { record: describe(compiled.schema), key: compiled.key }
  let d = docDef.type === 'record' ? { record: describeDoc(docDef.record, id), key: docDef.key ?? 'any' } : describeDoc(docDef, id)
  if (docDef.type === 'token') { d = { token: name }; c = describe(compiled) }
  if (canon(c) !== canon(d)) {
    differences++
    console.log(`DIFFERENT ${name}`)
    diff(c, d, '  ')
  }
}
function diff(a, b, at) {
  if (canon(a) === canon(b)) return
  if (a && b && typeof a === 'object' && typeof b === 'object' && !Array.isArray(a) && !Array.isArray(b)) {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (canon(a[k]) !== canon(b[k])) {
        if (a[k] && b[k] && typeof a[k] === 'object' && typeof b[k] === 'object' && !Array.isArray(a[k])) diff(a[k], b[k], `${at}${k}.`)
        else console.log(`  ${at}${k}: reference ${JSON.stringify(a[k])} / solar ${JSON.stringify(b[k])}`)
      }
    }
  } else {
    console.log(`  ${at}: reference ${JSON.stringify(a)} / solar ${JSON.stringify(b)}`)
  }
}
console.log(`${names.size} definitions compared, ${differences} different`)
// Definitions reachable in Solar's documents with nothing compiled to compare.
for (const [id, doc] of Object.entries(docs)) {
  for (const def of Object.keys(doc.defs)) {
    const n = def === 'main' ? id : `${id}#${def}`
    if (!allDefs.has(n)) console.log(`no compiled definition for ${n}`)
  }
}
