import { describe, it, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { setup } from '../support/harness.mjs';
import { FAKE_PNG_B64, IMAGE_TEXT } from '../support/fake-extension.mjs';
import { sse, j, user } from '../support/http.mjs';

describe('openai /v1/images/generations', () => {
  let s;
  before(async () => { s = await setup(); });
  after(async () => { await s?.stop(); });

  it('OpenMausBot custom-provider request returns b64_json and sends the aspect to the extension', async () => {
    const r = await s.post('/v1/images/generations', { model: 'gemini-image', prompt: 'a red apple', response_format: 'b64_json', size: '1536x1024', n: 1 });
    const b = await r.json();
    assert.equal(r.status, 200);
    assert.deepEqual(b.data, [{ b64_json: FAKE_PNG_B64 }]);
    assert.equal(typeof b.created, 'number');
    const cmd = s.ext.received.find((m) => m.type === 'RUN_IMAGE');
    assert.equal(cmd.prompt, 'a red apple');
    assert.equal(cmd.aspect, '16:9');
  });

  it('response_format url returns a data URL', async () => {
    const b = await (await s.post('/v1/images/generations', { prompt: 'cube', response_format: 'url' })).json();
    assert.equal(b.data[0].url, `data:image/png;base64,${FAKE_PNG_B64}`);
  });

  it('errors: 401 without token, 400 for bad input, 502 when Gemini makes no image', async () => {
    const noAuth = await fetch(`${s.base}/v1/images/generations`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"prompt":"x"}' });
    assert.equal(noAuth.status, 401);
    assert.equal((await s.post('/v1/images/generations', { prompt: ' ' })).status, 400);
    assert.equal((await s.post('/v1/images/generations', { prompt: 'x', n: 2 })).status, 400);
    const fail = await s.post('/v1/images/generations', { prompt: '[[FAIL]]' });
    assert.equal(fail.status, 502);
    assert.match((await fail.json()).error.message, /no image/);
  });
});

describe('image passthrough: chat cleanup, streaming, chat completions', () => {
  let s;
  before(async () => { s = await setup(); });
  after(async () => { await s?.stop(); });
  const lastImageCmd = () => s.ext.received.filter((m) => m.type === 'RUN_IMAGE').at(-1);

  it('asks the extension to delete the Gemini chat unless keep_chat is set', async () => {
    assert.equal((await s.post('/v1/images/generations', { prompt: 'a pear' })).status, 200);
    assert.equal(lastImageCmd().deleteChat, true);
    assert.equal((await s.post('/v1/images/generations', { prompt: 'a pear', keep_chat: true })).status, 200);
    assert.equal(lastImageCmd().deleteChat, false);
  });

  it('stream: true answers with image_generation.completed', async () => {
    const r = await s.post('/v1/images/generations', { prompt: 'a plum', stream: true });
    assert.equal(r.status, 200);
    assert.match(r.headers.get('content-type'), /text\/event-stream/);
    const done = (await sse(r)).find((e) => e.ev === 'image_generation.completed');
    const d = j(done.data);
    assert.equal(d.type, 'image_generation.completed');
    assert.equal(d.b64_json, FAKE_PNG_B64);
    assert.equal(d.output_format, 'png');
  });

  it('a streamed failure is an error event', async () => {
    const evs = await sse(await s.post('/v1/images/generations', { prompt: '[[FAIL]]', stream: true }));
    const err = evs.find((e) => e.ev === 'error');
    assert.match(j(err.data).error.message, /no image/);
  });

  it('chat completions with modalities image return message.images, without a chat turn', async () => {
    const turnsBefore = s.ext.runTurns.length;
    const r = await s.post('/v1/chat/completions', {
      model: 'gemini-test-flash', modalities: ['image', 'text'],
      messages: [user('hi'), { role: 'assistant', content: 'hello' }, user('draw a red apple, landscape format')]
    });
    assert.equal(r.status, 200);
    const msg = (await r.json()).choices[0].message;
    assert.equal(msg.content, IMAGE_TEXT);
    assert.deepEqual(msg.images, [{ type: 'image_url', image_url: { url: `data:image/png;base64,${FAKE_PNG_B64}` } }]);
    assert.equal(lastImageCmd().prompt, 'draw a red apple, landscape format');
    assert.equal(lastImageCmd().aspect, '16:9');
    assert.equal(s.ext.runTurns.length, turnsBefore, 'no text turn is sent');
  });

  it('streamed chat completions carry the picture in one delta', async () => {
    const evs = await sse(await s.post('/v1/chat/completions', {
      model: 'gemini-test-flash', modalities: ['image'], stream: true,
      image_config: { aspect_ratio: '9:16' }, messages: [user('a tower')]
    }));
    const chunks = evs.map((e) => j(e.data)).filter(Boolean);
    assert.equal(chunks[0].choices[0].delta.role, 'assistant');
    const withImage = chunks.find((c) => c.choices?.[0]?.delta?.images);
    assert.equal(withImage.choices[0].delta.images[0].image_url.url, `data:image/png;base64,${FAKE_PNG_B64}`);
    assert.equal(withImage.choices[0].delta.content, IMAGE_TEXT);
    assert.equal(chunks.at(-1).choices[0].finish_reason, 'stop');
    assert.equal(evs.at(-1).data, '[DONE]');
    assert.equal(lastImageCmd().aspect, '9:16');
  });

  it('chat completions reject an attached image to edit (400)', async () => {
    const r = await s.post('/v1/chat/completions', {
      model: 'gemini-test-flash', modalities: ['image'],
      messages: [{ role: 'user', content: [{ type: 'text', text: 'make it blue' }, { type: 'image_url', image_url: { url: `data:image/png;base64,${FAKE_PNG_B64}` } }] }]
    });
    assert.equal(r.status, 400);
  });
});

describe('images without an extension', () => {
  let s;
  before(async () => { s = await setup(false); });
  after(async () => { await s?.stop(); });

  it('returns 503, also for a stream and a chat image request', async () => {
    assert.equal((await s.post('/v1/images/generations', { prompt: 'x' })).status, 503);
    assert.equal((await s.post('/v1/images/generations', { prompt: 'x', stream: true })).status, 503);
    assert.equal((await s.post('/v1/chat/completions', { model: 'x', modalities: ['image'], stream: true, messages: [user('x')] })).status, 503);
  });
});
