'use strict';

class RestClient {
  constructor(baseUrl = 'http://127.0.0.1:8080') {
    this.baseUrl = new URL(baseUrl);
  }

  async request(path, query) {
    const url = new URL(path, this.baseUrl);
    if (query !== undefined) {
      url.searchParams.set('payload', query);
    }

    let response;
    try {
      response = await fetch(url);
    } catch (error) {
      throw new Error(`Request to ${url} failed: ${error.message}`, { cause: error });
    }

    if (!response.ok) {
      const body = await response.text();
      throw new Error(`Request to ${url} failed with HTTP ${response.status}: ${body}`);
    }
    return response;
  }

  async health() {
    return (await this.request('/health')).text();
  }

  async hello(payload) {
    return (await this.request('/hello', payload)).text();
  }

  async telemetry() {
    return (await this.request('/telemetry')).json();
  }
}

module.exports = { RestClient };
