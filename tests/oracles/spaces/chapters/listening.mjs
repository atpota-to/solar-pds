// Those outside who take part in a space: a syncer that is told what
// changes, an app that says who may come in, and what happens to all that
// is to be told while somebody is away. Test use only.
import { clock, play, sleep, world } from '../scene.mjs'
import { token, until } from '../book.mjs'
import { ROOM, app, arrive, authorize, credentialFor, delegation, keyPair, managed, member, note, spaceOf, stray, writers } from '../people.mjs'
import { desk } from './records.mjs'
import { heard } from './together.mjs'

const S = 'com.atproto.space.'
const M = 'com.atproto.memberspace.'
const make = (person, skey, policy) => person.app.post(`${S}createSpace`, { spaceType: ROOM, skey, policy })

let count = 0
// A syncer with an address of its own. `confirms` says what it answers when
// it is asked whether a registration is its own, `takes` when it is told
// something.
export const syncer = (page) => {
  const host = `syncer-${++count}.test`
  page.know(host, 'the syncer')
  const it = {
    endpoint: `https://${host}`,
    confirms: ({ json }) => [200, { challenge: json.challenge }],
    takes: () => [200],
    head: undefined,
  }
  it.heard = play(host, (request) => (request.nsid === `${S}confirmRegistration` ? it.confirms(request) : request.nsid === `${S}notifySpaceUpdate` ? it.takes(request) : undefined))
  it.asked = () => it.heard.filter(({ nsid }) => nsid === `${S}confirmRegistration`)
  it.told = (words) => it.heard.filter(({ nsid, json }) => nsid === `${S}notifySpaceUpdate` && (!words || json.token === words)).map(({ json }) => json)
  // The next update there is after the first `from`, in a form that says
  // whether it follows the one before.
  it.next = async (words, from) => {
    const { space, update } = await until('the syncer to be told', () => it.told(words)[from], 20)
    const { spaceRev, prevSpaceRev, repoRev, ...rest } = update
    const follows = prevSpaceRev === undefined ? 'nothing' : prevSpaceRev === it.head ? 'the one before' : 'something else'
    const later = !it.head || spaceRev > it.head
    it.head = spaceRev ?? it.head
    return { space, update: rest, follows, later, repoRev: typeof repoRev }
  }
  // Nothing more comes for a while, longer than a server waits to put
  // several updates into one.
  it.quiet = async (words, from) => {
    await sleep(4000)
    return it.told(words).length - from
  }
  return it
}

export const listening = (host, guest) => async (page) => {
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const space = spaceOf(alice, 'club')
  await page.must('a space', () => make(alice, 'club', member()))
  await page.must('a member', () => alice.app.post(`${M}putMembers`, { space, members: [{ did: bob.did, read: true, write: true }] }))
  const ear = syncer(page)
  const key = await keyPair()
  const register = async (notify = { endpoint: ear.endpoint, token: 'ours' }, person = bob) =>
    authorize(host, { space, credentialKey: key.did(), notify, delegationToken: await delegation(person, space) })
  const [mine, theirs] = [desk(alice, space), desk(bob, space)]

  // Registering.
  await page.step('one that does not know the challenge', () => {
    ear.confirms = () => [200, { challenge: 'something else' }]
    return register()
  })
  await page.step('one that says no', () => {
    ear.confirms = () => [400, { error: 'InvalidRequest', message: 'not mine' }]
    return register()
  })
  await page.step('one that answers with nothing', () => {
    ear.confirms = () => [200, {}]
    return register()
  })
  await page.step('one that is not there', () => register({ endpoint: 'https://nobody.test', token: 'ours' }))
  await page.step('one without TLS', () => register({ endpoint: 'http://syncer.test', token: 'ours' }))
  await page.step('one on this machine', () => register({ endpoint: 'https://127.0.0.1', token: 'ours' }))
  await page.step('what is no address', () => register({ endpoint: 'nonsense', token: 'ours' }))
  await page.step('one whose token is too long', () => register({ endpoint: ear.endpoint, token: 'x'.repeat(513) }))
  await page.step('nobody may register one', async () => authorize(host, { space, credentialKey: key.did(), notify: { endpoint: ear.endpoint, token: 'ours' } }))
  ear.confirms = ({ json }) => [200, { challenge: json.challenge }]
  const before = ear.asked().length
  await page.must('one that does', () => register(), ({ json }) => Object.keys(json))
  await page.step('how it is asked', () => ear.asked().at(-1), ({ method, nsid, headers, json }) => ({ method, nsid, type: headers['content-type'], who: headers.authorization ?? 'nobody', body: { ...json, challenge: json.challenge.length } }))

  // Being told. Each write is waited for, since several within a moment may
  // be told as one.
  let told = 0
  const tell = async (what, write) => {
    await page.step(what, async () => {
      const answer = await write()
      if (answer.status !== 200) return answer
      return ear.next('ours', told)
    })
    told = ear.told('ours').length
  }
  await tell('the authority writes', () => mine.create('one', note('one')))
  await tell('the authority writes again', () => mine.create('two', note('two')))
  await tell('the member writes', () => theirs.create('one', note('one')))
  await tell('the member writes again', () => theirs.put('one', note('one, changed')))
  await tell('the member writes many at once', () => theirs.apply(['two', 'three', 'four'].map((rkey) => ({ $type: `${S}applyWrites#create`, collection: 'test.solar.note', rkey, value: note(rkey) }))))
  await tell('the member takes one out', () => theirs.remove('two'))
  await tell('the member is taken out of those who wrote', () => alice.app.post(`${S}removeWriter`, { space, repo: bob.did }))
  await tell('the member writes and is back', () => theirs.create('five', note('five')))
  await page.step('how it is told', () => ear.heard.at(-1), ({ method, nsid, headers }) => ({ method, nsid, type: headers['content-type'], who: headers.authorization ?? 'nobody' }))
  await page.step('ten writes in a row', async () => {
    for (let i = 0; i < 10; i++) await theirs.put('five', note(`five, ${i}`))
    const { commit } = (await theirs.commit()).json
    await until('the last of them', () => ear.told('ours').some(({ update }) => update.repoRev === commit.rev), 20)
    let unbroken = true
    for (const { update } of ear.told('ours').slice(told)) {
      unbroken &&= update.prevSpaceRev === ear.head
      ear.head = update.spaceRev
    }
    told = ear.told('ours').length
    return { unbroken }
  })

  // Another place to be told at.
  await page.step('the same address with another token', () => register({ endpoint: ear.endpoint, token: 'another' }), ({ status }) => ({ status, asked: ear.asked().length - before }))
  await page.step('is told as well', async () => {
    await mine.create('three', note('three'))
    await until('both to be told', () => ear.told('another').length && ear.told('ours').length > told, 20)
    return { another: ear.told('another').length, ours: ear.told('ours').length - told }
  })
  told = ear.told('ours').length
  ear.head = ear.told('ours').at(-1)?.update.spaceRev

  // Renewing, and letting it lapse.
  await page.step('renewing asks nothing', () => register(), ({ status }) => ({ status, asked: ear.asked().length - before }))
  clock.moveOn(400)
  await page.step('renewed before it ends', () => register(), ({ status }) => status)
  clock.moveOn(400)
  await tell('and told after the first would have ended', () => mine.create('four', note('four')))
  await page.step('the one that was not renewed is told that it ended', () => until('it to be told', () => ear.told('another')[1], 20), ({ update: { spaceRev, ...rest } }) => ({ ...rest, spaceRev: spaceRev === ear.head }))
  await page.step('and then nothing more', async () => {
    const from = ear.told('another').length
    await tellNothing()
    return ear.quiet('another', from)
  })
  async function tellNothing() {
    await mine.create('five', note('five'))
    await ear.next('ours', told)
    told = ear.told('ours').length
  }
  clock.moveOn(700)
  await tell('a write after it ended', () => mine.create('six', note('six')))
  await page.step('and another', async () => {
    await mine.create('seven', note('seven'))
    return ear.quiet('ours', told)
  })
  await page.step('registering again', () => register(), ({ status }) => ({ status, asked: ear.asked().length - before }))
  ear.head = undefined
  await tell('a write after that', () => mine.create('eight', note('eight')))

  // A refusal ends it.
  await page.step('the member is taken off and asks again', async () => {
    const delegationToken = await delegation(bob, space)
    await alice.app.post(`${M}removeMembers`, { space, dids: [bob.did] })
    told = ear.told('ours').length
    return authorize(host, { space, credentialKey: key.did(), notify: { endpoint: ear.endpoint, token: 'ours' }, delegationToken })
  })
  await page.step('and is told nothing more', async () => {
    await sleep(3000)
    const from = ear.told('ours').length
    await mine.create('nine', note('nine'))
    return ear.quiet('ours', from)
  })

  // The space goes.
  await page.must('the authority registers one', () => register({ endpoint: ear.endpoint, token: 'hers' }, alice), ({ status }) => status)
  await page.step('the space is deleted', async () => {
    await alice.app.post(`${S}deleteSpace`, { space })
    return until('it to be told', () => ear.told('hers').find(({ update }) => update.$type.endsWith('#spaceDeleted')), 20)
  })
  await page.step('the one that ended before is told as well', () => until('it to be told', () => ear.told('another').at(-1).update.$type.endsWith('#spaceDeleted'), 20))
  await page.step('asking again', () => register({ endpoint: ear.endpoint, token: 'hers' }, alice))
}

// ── An app that says who may come in ──
export const managedSpaces = (host, guest) => async (page) => {
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const dora = await arrive(page, host, 'dora')
  // What the app says of each, and what it was asked.
  const says = { [bob.did]: { read: true, write: true }, [dora.did]: { read: true, write: true } }
  const nobody = { read: false, write: false }
  let answer = ({ query }) => [200, says[query.repo] ?? nobody]
  const heardHere = play(`club-${++count}.test`, (request) => answer(request))
  page.know(`club-${count}.test`, "the app's server")
  const manager = await stray(page, 'the app', undefined, { services: { club: `https://club-${count}.test`, other: `https://club-${count}.test` } })
  const space = spaceOf(alice, 'club')
  const lately = async (work) => {
    const from = heardHere.length
    const result = await work()
    return { result, asked: heardHere.slice(from).filter(({ nsid }) => nsid === 'com.atproto.managedspace.checkAccess') }
  }
  const counted = ({ result, asked }) => ({ answer: result.json?.error ? { status: result.status, ...result.json } : result.status, asked: asked.length })
  const enter = (person, more) => credentialFor(host, space, person, more).then(({ answer }) => answer)

  await page.step('a policy that names no app', () => make(alice, 'club', { $type: 'com.atproto.managedspace.policy' }))
  await page.step('a policy that names an app without its service', () => make(alice, 'none', managed(manager.did)))
  await page.step('a policy that names what is no DID', () => make(alice, 'neither', managed('the app#club')))
  await page.must('a managed space', () => make(alice, 'club', managed(`${manager.did}#club`)))
  await page.must('one the app lets in', () => lately(() => enter(bob)), counted)
  await page.step('how it is asked', () => heardHere.at(-1), ({ method, nsid, query, headers }) => {
    const [scheme, words] = headers.authorization.split(' ')
    return { method, nsid, query, scheme, token: token(words) }
  })
  await page.step('one it does not', () => {
    says[bob.did] = { read: false, write: true }
    return lately(() => enter(bob))
  }, counted)
  await page.step('one who may read alone', () => {
    says[bob.did] = { read: true, write: false }
    return lately(() => enter(bob))
  }, counted)
  await page.step('the authority, of whom nobody is asked', () => lately(() => enter(alice)), counted)
  await page.step('nobody', () => lately(() => enter()), counted)
  await page.step('nobody, where the app lets anybody in', () => {
    says[undefined] = { read: true, write: false }
    return lately(() => enter())
  }, counted)
  const known = await app(page, 'known-app')
  await page.step('by an app that says what it is', () => lately(async () => enter(bob, { clientAttestation: await known.attest(`${alice.did}#atproto_pds`) })), ({ result, asked }) => ({ status: result.status, query: asked.at(-1)?.query }))

  // Writing in it.
  const reader = await credentialFor(host, space, alice)
  const list = async () => (await writers(host, reader)).json.repos.map(({ repo }) => repo)
  await page.step('one who may read alone writes, and is not among those who wrote', async () => {
    const from = heardHere.length
    const { status } = await desk(bob, space).create('one', note('one'))
    await until('the app to be asked', () => heardHere.length > from)
    await sleep(1000)
    return { status, list: await list() }
  })
  await page.step('one who may write is', async () => {
    says[bob.did] = { read: true, write: true }
    await desk(bob, space).create('two', note('two'))
    return heard(host, alice, space, bob, guest)
  }, ({ repo, data }) => ({ repo, data }))
  await page.step('a neighbour of the authority writes', async () => {
    await desk(dora, space).create('one', note('one'))
    return heard(host, alice, space, dora, host)
  }, ({ repo, data }) => ({ repo, data }))
  await page.step('the authority writes, of whom nobody is asked', async () => {
    const from = heardHere.length
    await desk(alice, space).create('one', note('one'))
    await heard(host, alice, space, alice, host)
    return heardHere.length - from
  })
  await page.step('one who may no longer write writes, and stays in the list as he was', async () => {
    const rev = async () => (await writers(host, reader)).json.repos.find(({ repo }) => repo === bob.did).repoRev
    const was = await rev()
    says[bob.did] = { read: true, write: false }
    const from = heardHere.length
    await desk(bob, space).create('three', note('three'))
    await until('the app to be asked', () => heardHere.length > from)
    await sleep(1000)
    return (await rev()) === was
  })

  // An app that does not answer as it should.
  says[bob.did] = { read: true, write: true }
  const wrong = {
    'with half an answer': () => [200, { read: true }],
    'with something else': () => [200, { read: 'yes', write: 'yes' }],
    'with nothing': () => [200],
    'that nothing is there': () => [404, { error: 'NotFound', message: 'nothing' }],
    'that it may not be asked': () => [403, { error: 'Forbidden', message: 'no' }],
    'that it is busy': () => [503, { error: 'Busy', message: 'later' }, { 'retry-after': '5' }],
    'by sending elsewhere': () => [302, undefined, { location: 'https://club.elsewhere.test/xrpc/com.atproto.managedspace.checkAccess' }],
  }
  for (const [name, one] of Object.entries(wrong)) {
    answer = one
    await page.step(`one that answers ${name}`, () => enter(bob))
  }
  answer = () => new Promise(() => {})
  await page.step('one that does not answer', () => enter(bob))
  await page.step('and the authority all the same', () => enter(alice), ({ status }) => status)
  answer = ({ query }) => [200, says[query.repo] ?? nobody]
  await page.step('an app that is not there', async () => {
    await alice.app.post(`${S}updateSpace`, { space, policy: managed('did:web:nobody.test#club') })
    return enter(bob)
  })
  await page.step('a service it does not have', async () => {
    await alice.app.post(`${S}updateSpace`, { space, policy: managed(`${manager.did}#none`) })
    return enter(bob)
  })
}

// ── Away and back ──
// A server tries again by itself: after a minute at most the first time,
// and by its own clock, which the test does not move. So this chapter waits.
export const away = (host, guest) => async (page) => {
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const space = spaceOf(alice, 'club')
  await page.must('a space', () => make(alice, 'club', member({ publicRead: true })))
  await page.must('a member', () => alice.app.post(`${M}putMembers`, { space, members: [{ did: bob.did, read: true, write: true }] }))
  const ear = syncer(page)
  const key = await keyPair()
  await page.must('a syncer', async () => authorize(host, { space, credentialKey: key.did(), notify: { endpoint: ear.endpoint, token: 'ours' } }), ({ status }) => status)
  const credential = await credentialFor(host, space, alice)
  const theirs = desk(bob, space)
  const wait = async (what, look) => {
    clock.moveOn(65)
    return until(what, look, 100)
  }

  await page.must('the host is away while the member writes', () => host.away(() => new Response('', { status: 503 }), async () => {
    const statuses = []
    for (const rkey of ['one', 'two', 'three']) statuses.push((await theirs.create(rkey, note(rkey))).status)
    if (statuses.some((status) => status !== 200)) throw new Error(`the member may not write: ${statuses}`)
    await sleep(3000)
    return statuses
  }), (statuses) => statuses)
  await page.step('it is back, and has not heard', () => writers(host, credential), ({ json }) => json.repos)
  await page.step('it hears of the last write by itself', async () => {
    const { commit } = (await theirs.commit()).json
    return wait('the host to hear', async () => (await writers(host, credential)).json.repos?.find(({ repo, repoRev }) => repo === bob.did && repoRev === commit.rev))
  }, ({ repo, data }) => ({ repo, data }))
  await page.step('and the syncer with it', () => until('the syncer to be told', () => ear.told('ours').at(-1), 20), ({ update: { $type, repo, data } }) => ({ $type, repo, data }))
  await page.step('the space is deleted while the syncer is away', async () => {
    ear.takes = () => [503, { error: 'Busy', message: 'later' }]
    const answer = await alice.app.post(`${S}deleteSpace`, { space })
    await until('the syncer to be tried', () => ear.told('ours').some(({ update }) => update.$type.endsWith('#spaceDeleted')), 20)
    return answer
  })
  await page.step('it is told once it is back', async () => {
    ear.takes = () => [200]
    const from = ear.told('ours').length
    return wait('the syncer to be told', () => ear.told('ours').slice(from).find(({ update }) => update.$type.endsWith('#spaceDeleted')))
  })
}
