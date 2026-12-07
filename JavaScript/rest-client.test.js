'use strict';

const assert = require('node:assert/strict');
const http = require('node:http');
const { after, before, test } = require('node:test');
const { RestClient } = require('./rest-client');

let server;
let client;
let requests;

before(async () => {
  requests = [];
  server = http.createServer((request, response) => {
    requests.push(request.url);
    const url = new URL(request.url, 'http://localhost');
    if (url.pathname === '/health') {
      response.end('ok');
    } else if (url.pathname === '/hello') {
      response.end('REST message');
    } else if (url.pathname === '/telemetry') {
      response.setHeader('content-type', 'application/json');
      response.end(JSON.stringify({ rest: { requests: 1 } }));
    } else {
      response.writeHead(404);
      response.end('not found');
    }
  });
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  client = new RestClient(`http://127.0.0.1:${server.address().port}`);
});

after(async () => {
  if (server?.listening) {
    await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
  }
});

test('reads health, hello and telemetry responses', async () => {
  assert.equal(await client.health(), 'ok');
  assert.equal(await client.hello(), 'REST message');
  assert.deepEqual(await client.telemetry(), { rest: { requests: 1 } });
  assert.deepEqual(requests.slice(-3), ['/health', '/hello', '/telemetry']);
});

test('encodes an optional payload in the hello query', async () => {
  const payload = 'spaces & symbols + \u2603';
  assert.equal(await client.hello(payload), 'REST message');
  const url = new URL(requests.at(-1), 'http://localhost');
  assert.equal(url.searchParams.get('payload'), payload);
  assert.equal(Array.from(url.searchParams).length, 1);
});

test('surfaces HTTP failures with status and response body', async () => {
  await assert.rejects(client.request('/missing'), /HTTP 404: not found/);
});

test('surfaces network failures with the requested URL', async () => {
  await assert.rejects(new RestClient('http://127.0.0.1:0').health(), /Request to http:\/\/127\.0\.0\.1:0\/health failed:/);
});
