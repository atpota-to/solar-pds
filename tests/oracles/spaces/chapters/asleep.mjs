// A server whose machine is off for the night, and what the others did
// meanwhile. It is not one that answers badly: the program has ended, and
// what stands in front of it answers in its place, with a status of its own,
// 530, after which the reference does not try again. So what was said to it
// is lost, unless it asks once it is awake. Test use only.
import { clock, traffic } from '../scene.mjs'
import { until } from '../book.mjs'
import { ROOM, arrive, authorize, credentialFor, delegation, keyPair, member, note, read, spaceOf, writers } from '../people.mjs'
import { desk } from './records.mjs'
import { syncer } from './listening.mjs'
import { heard } from './together.mjs'

const S = 'com.atproto.space.'
const M = 'com.atproto.memberspace.'
const HOUR = 3600

export const asleep = (host, guest) => async (page) => {
  const alice = await arrive(page, host, 'alice')
  const bob = await arrive(page, guest, 'bob')
  const space = spaceOf(alice, 'club')
  const theirs = desk(bob, space)
  await page.must('a space', () => alice.app.post(`${S}createSpace`, { spaceType: ROOM, skey: 'club', policy: member() }))
  await page.must('a member', () => alice.app.post(`${M}putMembers`, { space, members: [{ did: bob.did, read: true, write: true }] }))
  const ear = syncer(page)
  await page.must('a syncer', async () =>
    authorize(host, { space, credentialKey: (await keyPair()).did(), notify: { endpoint: ear.endpoint, token: 'ours' }, delegationToken: await delegation(bob, space) }), ({ status }) => status)
  await page.must('the member writes, and the host hears of it', async () => {
    await theirs.create('one', note('one'))
    return heard(host, alice, space, bob, guest)
  }, ({ repo, data }) => ({ repo, data }))

  // Whatever was said to a server from some moment on.
  let from = traffic.length
  const said = (nsid, to) => traffic.slice(from).filter((one) => one.host === to.hostname && one.nsid === S + nsid)
  // Whoever could not be told something is left alone for up to a minute,
  // which is measured by a clock the test does not move.
  const wait = () => heard(host, alice, space, bob, guest, 75)
  const repo = ({ repo, data }) => ({ repo, data })

  await page.must('the member writes in the night', () => host.asleep(async () => {
    clock.moveOn(HOUR)
    const { status } = await theirs.create('two', note('two'))
    await until('the host to be told in vain', () => said('notifyRepoUpdate', host).length)
    const [told] = said('notifyRepoUpdate', host)
    clock.moveOn(7 * HOUR)
    from = traffic.length
    return { status, told: told.status }
  }), (seen) => seen)
  // His server may say it once more, but not as soon as this.
  await page.step('the host is awake, and hears of it soon', () => heard(host, alice, space, bob, guest).then(() => 'it did', () => 'it did not'))
  // The look at where he is now is a question of the same kind.
  await page.step('since it asked', () => said('getLatestCommit', guest).filter(({ status }) => status === 200).length > 1)

  // From then on it is as it was before.
  await page.step('the member writes in the morning', () => theirs.create('three', note('three')).then(wait), repo)
  await page.step('who wrote', async () => writers(host, await credentialFor(host, space, alice)), ({ json }) => json.repos.map(({ $type, repo, data }) => ({ $type, repo, data })))
  await page.step('and all of it is there', async () => read(guest, await credentialFor(host, space, alice), bob.did, 'listRecords', { repo: bob.did }), ({ json }) => json.records.map(({ rkey }) => rkey))
  await page.step('those whose registration ended in the night are told so once', async () => {
    const ended = () => ear.told('ours').filter(({ update }) => update.$type.endsWith('#registrationExpired'))
    await until('the syncer to be told', () => ended().length, 20)
    await ear.quiet('ours', 0)
    return ended().length
  })

  // The other way round: a server that has something to say, and falls
  // asleep before it could.
  await page.must('the host is away while the member writes', () => host.away(() => new Response('', { status: 503 }), async () => {
    from = traffic.length
    const { status } = await theirs.create('four', note('four'))
    await until('the host to be told in vain', () => said('notifyRepoUpdate', host).length)
    return status
  }), (status) => status)
  await guest.asleep(async () => clock.moveOn(8 * HOUR))
  await page.step('his server slept meanwhile, and says it when it is awake', wait, repo)
}
