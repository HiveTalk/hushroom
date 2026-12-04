# cordn-web backup fixtures

`cordn-web-plain.json` and `cordn-web-passphrase.json` in this directory were written by
**cordn-web's own export code** — `exportClientData` in `src/lib/services/chatBackup.svelte.ts`,
with the passphrase envelope sealed by the real `chatBackupWorker.ts` — not by a Kotlin test
reproducing the same parameters. That is the point of them: they prove Staircase reads what
cordn-web actually writes, down to the field order and the PBKDF2 and AES-GCM parameters.

Written from cordn-web **0.6.0** (github.com/Cordn-msg/cordn-web), in its
vitest browser lane: real Chromium, real IndexedDB, the real backup worker.

## What is in them

| | |
|---|---|
| group id | `58ae621c-3044-48b9-a368-31d152bd87f8` |
| MLS epoch | `1` |
| members | 1 |
| stored messages | 3 (a rename's system message, then 2 chat messages) |
| owner pubkey | `4f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa` |
| active account id | `staircase-fixture-account` |
| coordinator key | `efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef` |
| passphrase (locked file) | `correct horse battery staple` |

The group is renamed once before the messages are sent, so `stateBase64` carries a real Commit
and the state Staircase reads back is at epoch 1 rather than a just-created epoch 0.
It has one member: a second one would need a faked `ConsumeKeyPackage` returning a signed key
package publication event that cordn-web's `parseConsumedPublishedKeyPackage` accepts, which is a
great deal of harness for a fixture — the multi-member case is covered in Kotlin against our own
MLS engine instead (`StateCodecTest`).

## The test key

The account's secret key is
`1111111111111111111111111111111111111111111111111111111111111111`, whose pubkey is
`4f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa`. **It is a test key and nothing else.** It is published here on purpose:
the plain fixture carries it in `accounts[0].signer.key`, exactly as a real unencrypted cordn-web
backup carries a real nsec — which is why an unencrypted export is an explicit opt-in behind a
warning. Never use this key for anything.

## Making them again

Clone cordn-web, add the two files below, then:

```
pnpm install
pnpm exec playwright install chromium
pnpm vitest run --project client src/lib/services/staircaseBackupFixture.svelte.test.ts
```

The files land in `fixtures-out/`; copy the two JSON files here and update the table above from
`fixtures-out/facts.json`. The group id is a fresh uuid on every run, so the table is read off the
run whose output was committed.

### `src/lib/services/staircaseBackupFixture.svelte.test.ts`

```ts
/**
 * Writes the Staircase test fixtures with cordn-web's OWN export code.
 *
 * Staircase (the Kotlin client) reads and writes this backup format, and its tests must run
 * against files cordn-web actually produced — not against a hand-made file that reproduces the
 * same parameters. So this suite runs in the browser lane (real Chromium, real IndexedDB, the
 * real `chatBackupWorker` doing PBKDF2 and AES-GCM), builds one account, one coordinator and one
 * group with two messages through cordn-web's own services, and calls `exportClientData` twice:
 * once plain and once with a passphrase.
 *
 * Each file is POSTed to the dev server (see fixture-writer.plugin.mjs) and lands in
 * `fixtures-out/`. The harness around the group — a fake coordinator transport and a stub key
 * package service — is the same one `persistenceBoundary.svelte.test.ts` uses; the export path
 * itself is untouched.
 *
 * The account's key is a TEST KEY, published in Staircase's fixture README:
 *   secret key 1111111111111111111111111111111111111111111111111111111111111111
 *   pubkey     4f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa
 *
 * Run it with:
 *   pnpm vitest run --project client src/lib/services/staircaseBackupFixture.svelte.test.ts
 */
import { describe, expect, test, vi } from 'vitest';
import { browser } from '$app/environment';
import {
	base64ToBytes,
	bytesToBase64,
	clientStateDecoder,
	encode,
	generateKeyPackage,
	keyPackageEncoder,
	privateKeyPackageEncoder
} from 'ts-mls';
import {
	createCordnMetadataCapabilities,
	createCredential,
	getCordnCipherSuite
} from '$lib/services/chatMlsUtils';
import { AccountManager } from 'applesauce-accounts';
import { registerCommonAccountTypes } from 'applesauce-accounts/accounts';

const SECRET_KEY = '11'.repeat(32);
const PUBKEY = '4f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa';
const ACCOUNT_ID = 'staircase-fixture-account';
const COORDINATOR_KEY = 'ef'.repeat(32);
const PASSPHRASE = 'correct horse battery staple';

const account = { id: ACCOUNT_ID, pubkey: PUBKEY };

async function makeKeyPackage(pubkey: string) {
	const cipherSuite = await getCordnCipherSuite();
	const nowSeconds = Math.floor(Date.now() / 1000);
	return generateKeyPackage({
		credential: createCredential(pubkey),
		cipherSuite,
		capabilities: createCordnMetadataCapabilities(),
		lifetime: {
			notBefore: BigInt(nowSeconds - 86400),
			notAfter: BigInt(nowSeconds + 3153600000)
		}
	});
}

// ---- fake coordinator transport (msg_64 stored verbatim, as the server does)
let postCursor = 0;
const stored: Array<{ cursor: number; gid: string; msg_64: string; at: number }> = [];

const fakeClient = {
	async PostGroupMessage(input: { gid: string; msg_64: string }) {
		const msg_64 = bytesToBase64(base64ToBytes(input.msg_64));
		const cursor = ++postCursor;
		stored.push({ cursor, gid: input.gid, msg_64, at: Math.floor(Date.now() / 1000) });
		return { cursor, at: Math.floor(Date.now() / 1000), gid: input.gid };
	},
	async FetchManyGroupMessages(input: { groups: Array<{ gid: string; after?: number }> }) {
		const out: typeof stored = [];
		for (const req of input.groups) {
			for (const m of stored) {
				if (m.gid !== req.gid) continue;
				if (req.after !== undefined && m.cursor <= req.after) continue;
				out.push(m);
			}
		}
		return { messages: out };
	}
};

vi.mock('$lib/services/chatRuntime', () => ({
	assertCoordinatorOperationActive: vi.fn(),
	getCoordinatorClient: vi.fn(() => fakeClient),
	requireActiveAccount: vi.fn(() => account),
	withCoordinatorClient: vi.fn(
		(_a: unknown, _k: string, op: (c: typeof fakeClient) => Promise<unknown>) => op(fakeClient)
	),
	withCoordinatorClientRetry: vi.fn(
		(_a: unknown, _k: string, op: (c: typeof fakeClient) => Promise<unknown>) => op(fakeClient)
	)
}));

// A REAL applesauce AccountManager holding one real nsec account, so `manager.toJSON()` — which
// is what the backup's `accounts[]` is — is applesauce's own SerializedAccount, not a literal.
// Built in the mock factory rather than taken from the real module so the relay pool is not
// imported into a test that never goes near a relay.
vi.mock('$lib/services/accountManager.svelte', () => {
	const manager = new AccountManager();
	registerCommonAccountTypes(manager);
	manager.fromJSON([
		{
			id: 'staircase-fixture-account',
			type: 'nsec',
			pubkey: '4f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa',
			signer: { key: '11'.repeat(32) }
		}
	]);
	manager.setActive('staircase-fixture-account');
	return { manager, activeAccount: manager.active$, logout: () => manager.clearActive() };
});

// One coordinator row, the shape chatCoordinators holds and the exporter copies verbatim.
vi.mock('$lib/services/chatCoordinators.svelte', () => ({
	markCoordinatorUsed: vi.fn(),
	importChatCoordinators: vi.fn(),
	chatCoordinatorsStore: {
		coordinators: [
			{
				id: 'staircase-fixture-coordinator',
				pubkey: 'ef'.repeat(32),
				label: 'Fixture coordinator',
				relays: ['wss://relay.example/one', 'wss://relay.example/two'],
				relaysResolvedAt: 1760000000000,
				isDefault: true,
				color: '#336699',
				createdAt: 1759900000000,
				lastUsedAt: 1760000500000
			}
		]
	}
}));

vi.mock('$lib/services/chatWelcomeNotifications.svelte', () => ({
	getWelcomeNotification: vi.fn(),
	markWelcomeAccepted: vi.fn()
}));
vi.mock('$lib/services/chatJoinRequests.svelte', () => ({ removeSentJoinRequest: vi.fn() }));
vi.mock('$lib/services/chatGroupWatchStatus.svelte', () => ({
	isGroupActivelyWatched: vi.fn(() => true),
	isGroupFeedLive: vi.fn(() => true)
}));
vi.mock('$lib/services/nativeBridge', () => ({
	advanceNativeCursor: vi.fn(),
	groupFetchWatermark: vi.fn(() => 0)
}));
vi.mock('$lib/queries/chatKeyPackageQueries', () => ({
	fetchCoordinatorAvailableKeyPackages: vi.fn(async () => [])
}));
vi.mock('$lib/query-client', () => ({
	queryClient: {
		invalidateQueries: vi.fn(),
		removeQueries: vi.fn(),
		fetchQuery: vi.fn((opts: { queryFn: () => Promise<unknown> }) => opts.queryFn())
	}
}));
vi.mock('$lib/services/multiDevice.svelte', () => ({
	onGroupStateAdvance: vi.fn(),
	isMultiDeviceActive: vi.fn(() => false),
	reconcileMultiDeviceNow: vi.fn(async () => ({
		status: 'off',
		counts: { seeded: 0, fastForwarded: 0, skipped: 0, dropped: 0, ignored: 0 }
	})),
	reconcileTipForOutbound: vi.fn(async () => true),
	isGroupDocumentPullUnresolved: vi.fn(() => false)
}));
vi.mock('$lib/services/chatKeyPackages.svelte', () => ({
	createChatKeyPackage: vi.fn(async () => {
		const generated = await makeKeyPackage(
			'4f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa'
		);
		return {
			keyPackage: generated.publicPackage,
			privateKeyPackage: generated.privatePackage,
			record: {
				id: 'kp-1',
				ownerPubkey: '4f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa',
				label: 'kp',
				isLastResort: false,
				keyPackageRef: 'kp-ref-1',
				keyPackageBase64: bytesToBase64(encode(keyPackageEncoder, generated.publicPackage)),
				privateKeyPackageBase64: bytesToBase64(
					encode(privateKeyPackageEncoder, generated.privatePackage)
				),
				cipherSuite: 'MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519',
				createdAt: Date.now(),
				publishedCoordinatorKeys: []
			}
		};
	}),
	pruneZombieKeyPackages: vi.fn(async () => {}),
	getChatKeyPackage: vi.fn(),
	decodeStoredKeyPackage: vi.fn()
}));

import {
	createChatGroup,
	getChatGroup,
	sendChatGroupMessage,
	updateChatGroupMetadata,
	reloadChatGroupsForOwner
} from './chatGroups.svelte';
import { exportClientData } from './chatBackup.svelte';

async function writeFixture(name: string, body: string) {
	const res = await fetch(`/__staircase-fixture?name=${encodeURIComponent(name)}`, {
		method: 'POST',
		body
	});
	expect(res.ok, `the dev server must accept ${name}`).toBe(true);
}

describe('staircase backup fixtures', () => {
	test('cordn-web exports a plain and a passphrase-locked backup', async () => {
		expect(browser, 'this suite must run in the browser lane').toBe(true);

		const group = await createChatGroup({
			name: 'Fixture chat',
			description: 'One group, two messages, written by cordn-web',
			coordinatorKey: COORDINATOR_KEY,
			adminPubkeys: [PUBKEY]
		});
		// A rename is a real Commit, so the exported state is past epoch 0 rather than a
		// just-created group: the state Staircase reads back has a commit in it.
		await updateChatGroupMetadata({ groupId: group.id, name: 'Fixture chat' });
		await sendChatGroupMessage({ groupId: group.id, content: 'first fixture message' });
		await sendChatGroupMessage({ groupId: group.id, content: 'second fixture message' });
		await reloadChatGroupsForOwner(PUBKEY); // flush persistence, as a reload would

		const stateBase64 = getChatGroup(group.id)!.stateBase64;
		const state = clientStateDecoder(base64ToBytes(stateBase64), 0)![0];
		const epoch = state.groupContext.epoch;
		// Leaves live at the even indices of ts-mls's flat ratchet tree; a filled one is a member.
		const members = state.ratchetTree.filter((node, index) => index % 2 === 0 && !!node).length;

		const plain = await exportClientData({ includeMessages: true });
		const locked = await exportClientData({ includeMessages: true, passphrase: PASSPHRASE });

		const parsedPlain = JSON.parse(plain) as {
			manifest: { magic: string; encrypted: boolean };
			groups: Array<{ id: string; messages: unknown[] }>;
			coordinators: unknown[];
			accounts: unknown[];
		};
		expect(parsedPlain.manifest.magic).toBe('cordn-web-backup');
		expect(parsedPlain.manifest.encrypted).toBe(false);
		expect(parsedPlain.groups).toHaveLength(1);
		// Three stored messages: the rename's own system message, then the two chat messages.
		expect(parsedPlain.groups[0].messages).toHaveLength(3);
		expect(parsedPlain.coordinators).toHaveLength(1);
		expect(parsedPlain.accounts).toHaveLength(1);

		const parsedLocked = JSON.parse(locked) as {
			magic: string;
			encrypted: boolean;
			kdf: { algorithm: string; iterations: number };
		};
		expect(parsedLocked.encrypted).toBe(true);
		expect(parsedLocked.kdf.algorithm).toBe('PBKDF2');
		expect(parsedLocked.kdf.iterations).toBe(600000);

		await writeFixture('cordn-web-plain.json', plain);
		await writeFixture('cordn-web-passphrase.json', locked);
		await writeFixture(
			'facts.json',
			JSON.stringify(
				{
					groupId: group.id,
					epoch: epoch.toString(),
					members,
					messages: parsedPlain.groups[0].messages.length,
					chatMessages: 2,
					ownerPubkey: PUBKEY,
					activeAccountId: ACCOUNT_ID,
					coordinatorKey: COORDINATOR_KEY,
					passphrase: PASSPHRASE,
					cordnWebVersion: __APP_SEMVER__
				},
				null,
				2
			)
		);
	}, 120_000);
});
```

### `fixture-writer.plugin.mjs`

Plus two lines in `vite.config.ts`: the import, and `staircaseFixtureWriter()` in the `plugins`
array.

```js
/**
 * Staircase backup fixtures: a Vite dev-server endpoint the fixture test POSTs each exported
 * file to, so the file cordn-web's own export code produced lands on disk.
 *
 * The fixture test runs in vitest's browser lane (real Chromium, real IndexedDB, the real backup
 * worker), and a browser cannot write to the repository. `POST /__staircase-fixture?name=<file>`
 * writes the request body verbatim under `fixtures-out/`.
 */
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const OUT_DIR = resolve('fixtures-out');

export function staircaseFixtureWriter() {
	return {
		name: 'staircase-fixture-writer',
		configureServer(server) {
			server.middlewares.use('/__staircase-fixture', (req, res) => {
				if (req.method !== 'POST') {
					res.statusCode = 405;
					res.end('POST only');
					return;
				}
				const name = new URL(req.url, 'http://localhost').searchParams.get('name');
				if (!name || name.includes('..')) {
					res.statusCode = 400;
					res.end('name required');
					return;
				}
				const chunks = [];
				req.on('data', (chunk) => chunks.push(chunk));
				req.on('end', () => {
					const target = join(OUT_DIR, name);
					mkdirSync(dirname(target), { recursive: true });
					writeFileSync(target, Buffer.concat(chunks));
					res.statusCode = 200;
					res.end(target);
				});
			});
		}
	};
}
```
