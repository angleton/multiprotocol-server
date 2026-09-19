Feature: Synchronous work simulation across web protocols

  Scenario: Request the same synchronous work through every web protocol
    Given the server is running
    And I request 25 milliseconds of synchronous work
    When I send the synchronous work request through REST, GraphQL, SOAP, and WebSocket
    Then every web protocol response should succeed
    And telemetry should report 25 milliseconds of synchronous work for REST, GraphQL, SOAP, and WebSocket