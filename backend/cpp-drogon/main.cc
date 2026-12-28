#include <drogon/drogon.h>
#include <algorithm>
#include <drogon/WebSocketClient.h>
#include <drogon/WebSocketController.h>
#include <cstdlib>
#include <string>
#include <memory>
#include <mutex>
#include <unordered_map>
#include <vector>
#include <sstream>


namespace {
struct StreamProxySession {
    drogon::WebSocketClientPtr upstream_client;
    drogon::WebSocketConnectionPtr upstream_connection;
    std::weak_ptr<drogon::WebSocketConnection> downstream;
};
std::mutex streamSessionsMutex;
std::unordered_map<const drogon::WebSocketConnection*, std::shared_ptr<StreamProxySession>> streamSessions;
std::string upstreamWs() {
    const char* value = std::getenv("QOIN_AXUM_WS_URL");
    if (value && *value) return std::string(value);
    const char* hostport = std::getenv("QOIN_AXUM_HOSTPORT");
    return hostport && *hostport ? "ws://" + std::string(hostport) : "ws://127.0.0.1:8081";
}
}
class MarketStreamProxy : public drogon::WebSocketController<MarketStreamProxy> {
public:
    void handleNewMessage(const drogon::WebSocketConnectionPtr& connection,
                          std::string&& message,
                          const drogon::WebSocketMessageType&) override {
        std::shared_ptr<StreamProxySession> session;
        {
            std::lock_guard<std::mutex> lock(streamSessionsMutex);
            auto it = streamSessions.find(connection.get());
            if (it != streamSessions.end()) session = it->second;
        }
        if (session && session->upstream_connection && session->upstream_connection->connected()) {
            session->upstream_connection->send(message);
        }
    }
    void handleNewConnection(const drogon::HttpRequestPtr& request,
                              const drogon::WebSocketConnectionPtr& connection) override {
        auto session = std::make_shared<StreamProxySession>();
        session->downstream = connection;
        session->upstream_client = drogon::WebSocketClient::newWebSocketClient(upstreamWs());
        {
            std::lock_guard<std::mutex> lock(streamSessionsMutex);
            streamSessions[connection.get()] = session;
        }
        const auto symbol = request->getParameter("symbol");
        const auto symbols = request->getParameter("symbols");
        std::string path = "/internal/stream";
        if (!symbol.empty() || !symbols.empty()) {
            path += "?";
            if (!symbol.empty()) path += "symbol=" + drogon::utils::urlEncode(symbol);
            if (!symbol.empty() && !symbols.empty()) path += "&";
            if (!symbols.empty()) path += "symbols=" + drogon::utils::urlEncode(symbols);
        }
        std::weak_ptr<drogon::WebSocketConnection> downstream = connection;
        auto client = session->upstream_client;
        client->setMessageHandler([downstream](std::string&& message,
            const drogon::WebSocketClientPtr&, const drogon::WebSocketMessageType&) {
            if (auto target = downstream.lock()) {
                if (target->connected()) target->send(message);
            }
        });
        client->setConnectionClosedHandler([downstream](const drogon::WebSocketClientPtr&) {
            if (auto target = downstream.lock()) target->forceClose();
        });
        auto upstreamRequest = drogon::HttpRequest::newHttpRequest();
        upstreamRequest->setPath(path);
        const auto authorization = request->getHeader("authorization");
        if (!authorization.empty()) upstreamRequest->addHeader("authorization", authorization);
        client->connectToServer(upstreamRequest,
            [downstream, client, key = connection.get()](drogon::ReqResult result,
                const drogon::HttpResponsePtr&, const drogon::WebSocketClientPtr&) {
                if (result != drogon::ReqResult::Ok) {
                    if (auto target = downstream.lock()) {
                        target->send("{\"type\":\"stream.error\",\"error\":\"upstream market stream unavailable\"}");
                        target->forceClose();
                    }
                    std::lock_guard<std::mutex> lock(streamSessionsMutex);
                    streamSessions.erase(key);
                    return;
                }
                std::lock_guard<std::mutex> lock(streamSessionsMutex);
                auto it = streamSessions.find(key);
                if (it != streamSessions.end()) it->second->upstream_connection = client->getConnection();
            });
    }
    void handleConnectionClosed(const drogon::WebSocketConnectionPtr& connection) override {
        std::shared_ptr<StreamProxySession> session;
        {
            std::lock_guard<std::mutex> lock(streamSessionsMutex);
            auto it = streamSessions.find(connection.get());
            if (it != streamSessions.end()) {
                session = it->second;
                streamSessions.erase(it);
            }
        }
        if (session) {
            if (session->upstream_connection) session->upstream_connection->forceClose();
            if (session->upstream_client) session->upstream_client->stop();
        }
    }
    WS_PATH_LIST_BEGIN
    WS_PATH_ADD("/api/v1/stream");
    WS_PATH_LIST_END
};

namespace {
bool qoinOriginAllowed(const std::string& origin) {
    if (origin.empty()) return false;
    const char* configured = std::getenv("QOIN_CORS_ORIGINS");
    if (!configured || !*configured) return false;
    std::istringstream entries(configured);
    std::string candidate;
    while (std::getline(entries, candidate, ',')) {
        const auto first = candidate.find_first_not_of(" \\t");
        if (first == std::string::npos) continue;
        const auto last = candidate.find_last_not_of(" \\t");
        if (candidate.substr(first, last - first + 1) == origin) return true;
    }
    return false;
}
std::string upstream() {
    const char* value = std::getenv("QOIN_AXUM_URL");
    if (value && *value) return std::string(value);
    const char* hostport = std::getenv("QOIN_AXUM_HOSTPORT");
    return hostport && *hostport ? "http://" + std::string(hostport) : "http://127.0.0.1:8081";
}
void proxyGet(const drogon::HttpRequestPtr& incoming,
              std::function<void(const drogon::HttpResponsePtr&)>&& callback,
              const std::string& path,
              bool injectExecutionToken = false,
              bool injectLedgerMaintenanceToken = false) {
    auto client = drogon::HttpClient::newHttpClient(upstream());
    auto request = drogon::HttpRequest::newHttpRequest();
    request->setMethod(drogon::Get);
    request->setPath(path);
    request->addHeader("accept", "application/json");
    const auto authorization = incoming->getHeader("authorization");
    if (!authorization.empty()) request->addHeader("authorization", authorization);
    // Public clients never receive the operator execution secret. Only the
    // explicitly privileged order/reconciliation routes inject it server-side.
    if (injectExecutionToken) {
        const char* executionToken = std::getenv("QOIN_EXECUTION_TOKEN");
        if (!executionToken || !*executionToken) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "live execution is not configured on the gateway"}});
            error->setStatusCode(drogon::k503ServiceUnavailable);
            callback(error);
            return;
        }
        request->addHeader("x-qoin-execution-token", executionToken);
    } else {
        const auto executionToken = incoming->getHeader("x-qoin-execution-token");
        if (!executionToken.empty()) request->addHeader("x-qoin-execution-token", executionToken);
    }
    if (injectLedgerMaintenanceToken) {
        // Never forward a caller-supplied maintenance token on this public
        // diagnostics route; inject only the gateway's server-side secret.
        const char* operatorToken = std::getenv("QOIN_LEDGER_MAINTENANCE_TOKEN");
        if (!operatorToken || std::string(operatorToken).size() < 32) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "market-data diagnostics are not configured on the gateway"}});
            error->setStatusCode(drogon::k503ServiceUnavailable);
            callback(error);
            return;
        }
        request->addHeader("x-qoin-ledger-maintenance-token", operatorToken);
    } else {
        const auto ledgerMaintenanceToken = incoming->getHeader("x-qoin-ledger-maintenance-token");
        if (!ledgerMaintenanceToken.empty()) request->addHeader("x-qoin-ledger-maintenance-token", ledgerMaintenanceToken);
    }
    client->sendRequest(request, [callback = std::move(callback)](drogon::ReqResult result,
        const drogon::HttpResponsePtr& response) mutable {
        if (result != drogon::ReqResult::Ok || !response) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "flow engine unavailable"}});
            error->setStatusCode(drogon::k503ServiceUnavailable);
            callback(error);
            return;
        }
        auto forwarded = drogon::HttpResponse::newHttpResponse();
        forwarded->setStatusCode(response->getStatusCode());
        const auto location = response->getHeader("location");
        if (!location.empty()) {
            // Preserve Axum OAuth callback redirects through the public gateway.
            forwarded->addHeader("location", location);
        } else {
            forwarded->setContentTypeCode(drogon::CT_APPLICATION_JSON);
        }
        forwarded->setBody(std::string(response->getBody()));
        callback(forwarded);
    });
}

void proxyPostJson(const drogon::HttpRequestPtr& incoming,
                   std::function<void(const drogon::HttpResponsePtr&)>&& callback,
                   const std::string& path,
                   bool injectExecutionToken = false) {
    auto client = drogon::HttpClient::newHttpClient(upstream());
    auto request = drogon::HttpRequest::newHttpRequest();
    request->setMethod(drogon::Post);
    request->setPath(path);
    request->setContentTypeCode(drogon::CT_APPLICATION_JSON);
    request->addHeader("accept", "application/json");
    request->setBody(std::string(incoming->getBody()));
    const auto authorization = incoming->getHeader("authorization");
    if (!authorization.empty()) request->addHeader("authorization", authorization);
    const auto idempotencyKey = incoming->getHeader("idempotency-key");
    if (!idempotencyKey.empty()) request->addHeader("idempotency-key", idempotencyKey);
    // Public clients never receive the operator execution secret. Only the
    // explicitly privileged order/reconciliation routes inject it server-side.
    if (injectExecutionToken) {
        const char* executionToken = std::getenv("QOIN_EXECUTION_TOKEN");
        if (!executionToken || !*executionToken) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "live execution is not configured on the gateway"}});
            error->setStatusCode(drogon::k503ServiceUnavailable);
            callback(error);
            return;
        }
        request->addHeader("x-qoin-execution-token", executionToken);
    } else {
        const auto executionToken = incoming->getHeader("x-qoin-execution-token");
        if (!executionToken.empty()) request->addHeader("x-qoin-execution-token", executionToken);
    }
    const auto ledgerMaintenanceToken = incoming->getHeader("x-qoin-ledger-maintenance-token");
    if (!ledgerMaintenanceToken.empty()) request->addHeader("x-qoin-ledger-maintenance-token", ledgerMaintenanceToken);
    client->sendRequest(request, [callback = std::move(callback)](
        drogon::ReqResult result, const drogon::HttpResponsePtr& response) mutable {
        if (result != drogon::ReqResult::Ok || !response) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "flow engine unavailable"}});
            error->setStatusCode(drogon::k503ServiceUnavailable);
            callback(error);
            return;
        }
        auto forwarded = drogon::HttpResponse::newHttpResponse();
        forwarded->setStatusCode(response->getStatusCode());
        forwarded->setContentTypeCode(drogon::CT_APPLICATION_JSON);
        forwarded->setBody(std::string(response->getBody()));
        callback(forwarded);
    });
}
}

void proxyDelete(const drogon::HttpRequestPtr& incoming,
                 std::function<void(const drogon::HttpResponsePtr&)>&& callback,
                 const std::string& path) {
    auto client = drogon::HttpClient::newHttpClient(upstream());
    auto request = drogon::HttpRequest::newHttpRequest();
    request->setMethod(drogon::Delete);
    request->setPath(path);
    request->addHeader("accept", "application/json");
    const auto authorization = incoming->getHeader("authorization");
    if (!authorization.empty()) request->addHeader("authorization", authorization);
    client->sendRequest(request, [callback = std::move(callback)](
        drogon::ReqResult result, const drogon::HttpResponsePtr& response) mutable {
        if (result != drogon::ReqResult::Ok || !response) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "flow engine unavailable"}});
            error->setStatusCode(drogon::k503ServiceUnavailable);
            callback(error);
            return;
        }
        auto forwarded = drogon::HttpResponse::newHttpResponse();
        forwarded->setStatusCode(response->getStatusCode());
        forwarded->setContentTypeCode(drogon::CT_APPLICATION_JSON);
        forwarded->setBody(std::string(response->getBody()));
        callback(forwarded);
    });
}

void proxyPutJson(const drogon::HttpRequestPtr& incoming,
                  std::function<void(const drogon::HttpResponsePtr&)>&& callback,
                  const std::string& path) {
    auto client = drogon::HttpClient::newHttpClient(upstream());
    auto request = drogon::HttpRequest::newHttpRequest();
    request->setMethod(drogon::Put);
    request->setPath(path);
    request->setContentTypeCode(drogon::CT_APPLICATION_JSON);
    request->addHeader("accept", "application/json");
    request->setBody(std::string(incoming->getBody()));
    const auto authorization = incoming->getHeader("authorization");
    if (!authorization.empty()) request->addHeader("authorization", authorization);
    client->sendRequest(request, [callback = std::move(callback)](
        drogon::ReqResult result, const drogon::HttpResponsePtr& response) mutable {
        if (result != drogon::ReqResult::Ok || !response) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "flow engine unavailable"}});
            error->setStatusCode(drogon::k503ServiceUnavailable);
            callback(error);
            return;
        }
        auto forwarded = drogon::HttpResponse::newHttpResponse();
        forwarded->setStatusCode(response->getStatusCode());
        forwarded->setContentTypeCode(drogon::CT_APPLICATION_JSON);
        forwarded->setBody(std::string(response->getBody()));
        callback(forwarded);
    });
}

int main() {
    drogon::app().registerPreRoutingAdvice(
        [](const drogon::HttpRequestPtr& req, drogon::AdviceCallback&& stop,
           drogon::AdviceChainCallback&& pass) {
            if (req->path().rfind("/api/v1/", 0) != 0 || req->method() != drogon::Options) {
                pass();
                return;
            }
            const auto origin = req->getHeader("origin");
            if (!qoinOriginAllowed(origin)) {
                auto denied = drogon::HttpResponse::newHttpResponse();
                denied->setStatusCode(drogon::k403Forbidden);
                stop(denied);
                return;
            }
            auto response = drogon::HttpResponse::newHttpResponse();
            response->setStatusCode(drogon::k204NoContent);
            response->addHeader("Access-Control-Allow-Origin", origin);
            response->addHeader("Vary", "Origin");
            response->addHeader("Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, OPTIONS");
            response->addHeader("Access-Control-Allow-Headers", "Authorization, Content-Type, Idempotency-Key, X-Qoin-Internal-Key, X-Qoin-Execution-Token, X-Qoin-Ledger-Maintenance-Token");
            response->addHeader("Access-Control-Max-Age", "600");
            stop(response);
        });
    drogon::app().registerPostHandlingAdvice(
        [](const drogon::HttpRequestPtr& req, const drogon::HttpResponsePtr& response) {
            if (req->path().rfind("/api/v1/", 0) != 0) return;
            const auto origin = req->getHeader("origin");
            if (!qoinOriginAllowed(origin)) return;
            response->addHeader("Access-Control-Allow-Origin", origin);
            response->addHeader("Vary", "Origin");
        });
    drogon::app().registerHandler("/v1/signal", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/v1/signal");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/auth/request-code", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) { proxyPostJson(req, std::move(cb), "/auth/request-code"); }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/auth/verify-code", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) { proxyPostJson(req, std::move(cb), "/auth/verify-code"); }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/payments/deposit", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/payments/deposit");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/payments/withdraw", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/payments/withdraw");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/payments/balance", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/payments/balance");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/payments/transactions", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/payments/transactions");
    }, {drogon::Get});
    // Safaricom server-to-server callbacks are unauthenticated by design; Axum
    // correlates them to previously issued, unguessable provider request IDs.
    drogon::app().registerHandler("/api/v1/payments/callback/stk", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/payments/callback/stk?token=" + drogon::utils::urlEncode(req->getParameter("token")));
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/payments/callback/b2c/result", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/payments/callback/b2c/result?token=" + drogon::utils::urlEncode(req->getParameter("token")));
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/payments/callback/b2c/timeout", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/payments/callback/b2c/timeout?token=" + drogon::utils::urlEncode(req->getParameter("token")));
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/auth/me", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) { proxyGet(req, std::move(cb), "/auth/me"); }, {drogon::Get});
    drogon::app().registerHandler("/health", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) { proxyGet(req, std::move(cb), "/health"); }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/state", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto symbol = req->getParameter("symbol");
        proxyGet(req, std::move(cb), "/internal/state" + (symbol.empty() ? "" : "?symbol=" + drogon::utils::urlEncode(symbol)));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/datasets", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        std::string path = "/internal/datasets";
        const auto symbol = req->getParameter("symbol");
        const auto venue = req->getParameter("venue");
        const auto limit = req->getParameter("limit");
        bool hasParameter = false;
        const auto appendParameter = [&](const std::string& key, const std::string& value) {
            if (value.empty()) return;
            path += hasParameter ? "&" : "?";
            path += key + "=" + drogon::utils::urlEncode(value);
            hasParameter = true;
        };
        appendParameter("symbol", symbol);
        appendParameter("venue", venue);
        appendParameter("limit", limit);
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/market-data/coverage", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        std::string path = "/internal/market-data/coverage";
        const auto symbol = req->getParameter("symbol");
        const auto venue = req->getParameter("venue");
        if (!symbol.empty()) path += "?symbol=" + drogon::utils::urlEncode(symbol);
        if (!venue.empty()) path += (path.find('?') == std::string::npos ? "?" : "&") + std::string("venue=") + drogon::utils::urlEncode(venue);
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/market-data/providers/health", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto symbol = req->getParameter("symbol");
        const auto venue = req->getParameter("venue");
        const auto maxAge = req->getParameter("max_age_ms");
        if (symbol.empty() || symbol.size() > 96 || venue.empty() || venue.size() > 64) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "symbol and venue are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        std::string path = "/internal/market-data/providers/health?symbol=" + drogon::utils::urlEncode(symbol)
            + "&venue=" + drogon::utils::urlEncode(venue);
        if (!maxAge.empty()) path += "&max_age_ms=" + drogon::utils::urlEncode(maxAge);
        proxyGet(req, std::move(cb), path, false, true);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/vector/history", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto symbol = req->getParameter("symbol");
        const auto limit = req->getParameter("limit");
        const auto atMs = req->getParameter("at_ms");
        std::string path = "/internal/vector/history";
        if (!symbol.empty() || !limit.empty() || !atMs.empty()) {
            path += "?";
            bool hasParameter = false;
            if (!symbol.empty()) {
                path += "symbol=" + drogon::utils::urlEncode(symbol);
                hasParameter = true;
            }
            if (!limit.empty()) {
                if (hasParameter) path += "&";
                path += "limit=" + drogon::utils::urlEncode(limit);
                hasParameter = true;
            }
            if (!atMs.empty()) {
                if (hasParameter) path += "&";
                path += "at_ms=" + drogon::utils::urlEncode(atMs);
            }
        }
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/research/portfolio", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/research/portfolio");
    }, {drogon::Post});

    // Owner-authenticated trading preferences are stored by Axum in MongoDB.
    drogon::app().registerHandler("/api/v1/trading/preferences", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Put) proxyPutJson(req, std::move(cb), "/internal/trading/preferences");
        else proxyGet(req, std::move(cb), "/internal/trading/preferences");
    }, {drogon::Get, drogon::Put});

    // Owner-authenticated scanner controls and validated opportunity archive.
    drogon::app().registerHandler("/api/v1/scanner", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/scanner");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/scanner/opportunities", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/scanner/opportunities");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/scanner/start", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/scanner/start");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/scanner/stop", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/scanner/stop");
    }, {drogon::Post});
    // Durable, owner-authenticated live session control. Axum persists the
    // desired state and scanner worker lease in MongoDB; this proxy never owns
    // or terminates trading when the client connection closes.
    drogon::app().registerHandler("/api/v1/trading/sessions", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) proxyGet(req, std::move(cb), "/internal/trading/sessions");
        else if (req->method() == drogon::Post) proxyPostJson(req, std::move(cb), "/internal/trading/sessions");
        else {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "GET or POST is required"}});
            error->setStatusCode(drogon::k405MethodNotAllowed);
            cb(error);
        }
    }, {drogon::Get, drogon::Post});
    drogon::app().registerHandler("/api/v1/trading/sessions/command", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/trading/sessions/command");
    }, {drogon::Post});

    drogon::app().registerHandler("/api/v1/trading/kill-switch", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/trading/owner-kill-switch");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/trading/kill-switch/engage", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/trading/owner-kill-switch/engage");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/trading/kill-switch/release", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/trading/owner-kill-switch/release");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/trading/global-kill-switch", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/trading/kill-switch");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/trading/global-kill-switch/engage", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/trading/kill-switch/engage", true);
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/trading/global-kill-switch/release", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/trading/kill-switch/release", true);
    }, {drogon::Post});

    drogon::app().registerHandler("/api/v1/operating-cycle", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Put) proxyPutJson(req, std::move(cb), "/internal/operating-cycle");
        else proxyGet(req, std::move(cb), "/internal/operating-cycle");
    }, {drogon::Get, drogon::Put});
    drogon::app().registerHandler("/api/v1/operating-cycle/start", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/operating-cycle/start");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/operating-cycle/stop", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/operating-cycle/stop");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/multi-horizon", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/multi-horizon");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/market-horizons", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        std::string path = "/internal/market-horizons";
        const auto symbol = req->getParameter("symbol");
        const auto venue = req->getParameter("venue_id");
        const auto minEvents = req->getParameter("min_events");
        std::vector<std::string> query;
        if (!symbol.empty()) query.push_back("symbol=" + drogon::utils::urlEncode(symbol));
        if (!venue.empty()) query.push_back("venue_id=" + drogon::utils::urlEncode(venue));
        if (!minEvents.empty()) query.push_back("min_events=" + drogon::utils::urlEncode(minEvents));
        for (const auto& item : query) path += (path.find('?') == std::string::npos ? "?" : "&") + item;
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/investment-plan", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Put) proxyPutJson(req, std::move(cb), "/internal/investment-plan");
        else proxyGet(req, std::move(cb), "/internal/investment-plan");
    }, {drogon::Get, drogon::Put});
    drogon::app().registerHandler("/api/v1/paper-session", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/paper-session");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/paper-session/history", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        std::string path = "/internal/paper-session/history";
        const auto symbol = req->getParameter("symbol");
        const auto cycle = req->getParameter("cycle_id");
        const auto limit = req->getParameter("limit");
        std::vector<std::string> query;
        if (!symbol.empty()) query.push_back("symbol=" + drogon::utils::urlEncode(symbol));
        if (!cycle.empty()) query.push_back("cycle_id=" + drogon::utils::urlEncode(cycle));
        if (!limit.empty()) query.push_back("limit=" + drogon::utils::urlEncode(limit));
        for (const auto& item : query) path += (path.find('?') == std::string::npos ? "?" : "&") + item;
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/paper-session/runs", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto limit = req->getParameter("limit");
        proxyGet(req, std::move(cb), "/internal/paper-session/runs" + (limit.empty() ? std::string{} : "?limit=" + drogon::utils::urlEncode(limit)));
    }, {drogon::Get});

    // Poke product API: aliases the owner-authenticated simulated ledger and
    // operating-cycle lifecycle. It never exposes broker order submission.
    drogon::app().registerHandler("/api/v1/poke", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/poke");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/poke/config", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Put) proxyPutJson(req, std::move(cb), "/internal/poke/config");
        else proxyGet(req, std::move(cb), "/internal/poke/config");
    }, {drogon::Get, drogon::Put});
    drogon::app().registerHandler("/api/v1/poke/start", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/poke/start");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/poke/pause", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/poke/pause");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/poke/resume", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/poke/resume");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/poke/stop", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/poke/stop");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/poke/history", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        std::string path = "/internal/poke/history";
        const auto symbol = req->getParameter("symbol");
        const auto cycle = req->getParameter("cycle_id");
        const auto limit = req->getParameter("limit");
        std::vector<std::string> query;
        if (!symbol.empty()) query.push_back("symbol=" + drogon::utils::urlEncode(symbol));
        if (!cycle.empty()) query.push_back("cycle_id=" + drogon::utils::urlEncode(cycle));
        if (!limit.empty()) query.push_back("limit=" + drogon::utils::urlEncode(limit));
        for (const auto& item : query) path += (path.find('?') == std::string::npos ? "?" : "&") + item;
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/poke/runs", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto limit = req->getParameter("limit");
        proxyGet(req, std::move(cb), "/internal/poke/runs" + (limit.empty() ? std::string{} : "?limit=" + drogon::utils::urlEncode(limit)));
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/me", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/users/me");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/me/preferences", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Put) proxyPutJson(req, std::move(cb), "/internal/me/preferences");
        else proxyGet(req, std::move(cb), "/internal/me/preferences");
    }, {drogon::Get, drogon::Put});
    drogon::app().registerHandler("/api/v1/me/algorithm-selections", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) {
            const auto symbol = req->getParameter("symbol");
            proxyGet(req, std::move(cb), "/internal/me/algorithm-selections" +
                (symbol.empty() ? std::string{} : "?symbol=" + drogon::utils::urlEncode(symbol)));
        } else proxyPostJson(req, std::move(cb), "/internal/me/algorithm-selections");
    }, {drogon::Get, drogon::Post});
    drogon::app().registerHandler("/api/v1/me/algorithm-decision", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto symbol = req->getParameter("symbol");
        proxyGet(req, std::move(cb), "/internal/me/algorithm-decision" +
            (symbol.empty() ? std::string{} : "?symbol=" + drogon::utils::urlEncode(symbol)));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/me/algorithm-decision/executions", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto decisionId = req->getParameter("decision_id");
        if (decisionId.empty() || decisionId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid decision_id is required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/internal/me/algorithm-decision/executions?decision_id=" + drogon::utils::urlEncode(decisionId));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/notifications", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/notifications");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/notifications/unread-summary", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/notifications/unread-summary");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/notifications/record", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/notifications/record");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/notifications/mark-read", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/notifications/mark-read");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/notifications/preferences", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::HttpMethod::Get) proxyGet(req, std::move(cb), "/internal/notifications/preferences");
        else proxyPostJson(req, std::move(cb), "/internal/notifications/preferences");
    }, {drogon::Get, drogon::Post});
    drogon::app().registerHandler("/api/v1/brokers/configuration", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/brokers/configuration");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-oauth/ig/session", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& callback) {
        proxyPostJson(req, std::move(callback), "/broker-oauth/ig/session");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/broker-oauth/providers", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& callback) {
        proxyGet(req, std::move(callback), "/broker-oauth/providers");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-oauth/start", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& callback) {
        const auto broker = req->getParameter("broker_id");
        proxyGet(req, std::move(callback), "/broker-oauth/start?broker_id=" + drogon::utils::urlEncode(broker));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-oauth/callback", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& callback) {
        const auto code = req->getParameter("code");
        const auto state = req->getParameter("state");
        const auto error = req->getParameter("error");
        const auto errorDescription = req->getParameter("error_description");
        std::string path = "/broker-oauth/callback?code=" + drogon::utils::urlEncode(code)
            + "&state=" + drogon::utils::urlEncode(state);
        if (!error.empty()) path += "&error=" + drogon::utils::urlEncode(error);
        if (!errorDescription.empty()) path += "&error_description=" + drogon::utils::urlEncode(errorDescription);
        proxyGet(req, std::move(callback), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-oauth/accounts", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& callback) {
        const auto broker = req->getParameter("broker_id");
        proxyGet(req, std::move(callback), "/broker-oauth/accounts?broker_id=" + drogon::utils::urlEncode(broker));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-oauth/connections", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& callback) {
        proxyGet(req, std::move(callback), "/broker-oauth/connections");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-oauth/revoke", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& callback) {
        const auto broker = req->getParameter("broker_id");
        proxyPostJson(req, std::move(callback), "/broker-oauth/revoke?broker_id=" + drogon::utils::urlEncode(broker));
    }, {drogon::Post});
    // Descriptor-driven provider credential vault. The browser posts only an encrypted
    // envelope; Axum performs provider verification and stores the owner-scoped envelope.
    drogon::app().registerHandler("/api/v1/broker-credentials", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/broker-credentials");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-credentials/disconnect", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/broker-credentials/disconnect");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/broker-credentials/catalogue", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/broker-credentials/catalogue");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-credentials/public-key", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/broker-credentials/public-key");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/broker-credentials/{1}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& brokerId) {
        if (brokerId.empty() || brokerId.size() > 48
            || !std::all_of(brokerId.begin(), brokerId.end(), [](unsigned char c) {
                return (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_';
            })) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid broker_id is required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyPostJson(req, std::move(cb), "/broker-credentials/" + drogon::utils::urlEncode(brokerId));
    }, {drogon::Post});

    drogon::app().registerHandler("/api/v1/broker-funding/intents", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) proxyGet(req, std::move(cb), "/broker-funding/intents");
        else proxyPostJson(req, std::move(cb), "/broker-funding/intents");
    }, {drogon::Get, drogon::Post});

    drogon::app().registerHandler("/api/v1/broker-withdrawals/intents", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) proxyGet(req, std::move(cb), "/broker-withdrawals/intents");
        else proxyPostJson(req, std::move(cb), "/broker-withdrawals/intents");
    }, {drogon::Get, drogon::Post});

    drogon::app().registerHandler("/api/v1/broker-funding/methods/{1}/{2}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb,
        const std::string& brokerId, const std::string& accountId) {
        if (brokerId.empty() || brokerId.size() > 64 || accountId.empty() || accountId.size() > 256) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid broker_id and account_id are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/broker-funding/methods/" + drogon::utils::urlEncode(brokerId)
            + "/" + drogon::utils::urlEncode(accountId));
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/broker-withdrawals/methods/{1}/{2}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb,
        const std::string& brokerId, const std::string& accountId) {
        if (brokerId.empty() || brokerId.size() > 64 || accountId.empty() || accountId.size() > 256) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid broker_id and account_id are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/broker-withdrawals/methods/" + drogon::utils::urlEncode(brokerId)
            + "/" + drogon::utils::urlEncode(accountId));
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/broker-account-selections", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) proxyGet(req, std::move(cb), "/internal/broker-account-selections");
        else if (req->method() == drogon::Put) proxyPutJson(req, std::move(cb), "/internal/broker-account-selections");
        else {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "GET or PUT is required"}});
            error->setStatusCode(drogon::k405MethodNotAllowed);
            cb(error);
        }
    }, {drogon::Get, drogon::Put});

    drogon::app().registerHandler("/api/v1/broker-accounts/discover", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/broker-accounts/discover");
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/broker-accounts", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/broker-accounts");
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/broker-accounts/{1}/{2}/instruments", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb,
        const std::string& brokerId, const std::string& accountId) {
        if (brokerId.empty() || brokerId.size() > 64 || accountId.empty() || accountId.size() > 256) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid broker_id and account_id are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        const auto path = "/internal/broker-accounts/" + drogon::utils::urlEncode(brokerId)
            + "/" + drogon::utils::urlEncode(accountId) + "/instruments";
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/broker-accounts/{1}/{2}/capabilities", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb,
        const std::string& brokerId, const std::string& accountId) {
        if (brokerId.empty() || brokerId.size() > 64 || accountId.empty() || accountId.size() > 256) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid broker_id and account_id are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        const auto instrumentId = req->getParameter("instrument_id");
        if (instrumentId.empty() || instrumentId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid instrument_id is required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        const auto path = "/internal/broker-accounts/" + drogon::utils::urlEncode(brokerId)
            + "/" + drogon::utils::urlEncode(accountId) + "/capabilities?instrument_id="
            + drogon::utils::urlEncode(instrumentId);
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/broker-accounts/{1}/{2}/verify", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb,
        const std::string& brokerId, const std::string& accountId) {
        if (brokerId.empty() || brokerId.size() > 64 || accountId.empty() || accountId.size() > 256) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid broker_id and account_id are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        const auto path = "/internal/broker-accounts/" + drogon::utils::urlEncode(brokerId)
            + "/" + drogon::utils::urlEncode(accountId) + "/verify";
        proxyPostJson(req, std::move(cb), path);
    }, {drogon::Post});

    // Exness account-specific native API reads power the connected-instrument
    // catalogue used by the shared backtest and live-order screens.
    drogon::app().registerHandler("/api/v1/brokers/exness/connection", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto accountId = req->getParameter("account_id");
        if (accountId.empty() || accountId.size() > 20) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid Exness account_id is required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/internal/brokers/exness/connection?account_id=" + drogon::utils::urlEncode(accountId));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/brokers/exness/instrument", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto accountId = req->getParameter("account_id");
        const auto instrument = req->getParameter("instrument");
        if (accountId.empty() || accountId.size() > 20 || instrument.empty() || instrument.size() > 11) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid Exness account_id and instrument are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/internal/brokers/exness/instrument?account_id=" +
            drogon::utils::urlEncode(accountId) + "&instrument=" + drogon::utils::urlEncode(instrument));
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/brokers/exness/quote", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto accountId = req->getParameter("account_id");
        const auto instrumentId = req->getParameter("instrument_id");
        const auto instrument = req->getParameter("instrument");
        const auto selectedInstrument = instrumentId.empty() ? instrument : instrumentId;
        if (accountId.empty() || accountId.size() > 20 || selectedInstrument.empty() || selectedInstrument.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid Exness account_id and instrument are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        if (!instrumentId.empty()) {
            proxyGet(req, std::move(cb), "/internal/live/brokers/exness/quote?account_id=" +
                drogon::utils::urlEncode(accountId) + "&instrument_id=" + drogon::utils::urlEncode(instrumentId));
            return;
        }
        if (instrument.size() > 11) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "Exness instrument exceeds its supported symbol length"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/internal/brokers/exness/quote?account_id=" +
            drogon::utils::urlEncode(accountId) + "&instrument=" + drogon::utils::urlEncode(instrument));
    }, {drogon::Get});

    // Authenticated live order requests are proxied through the gateway. The
    // operator token is injected from the gateway environment and is never
    // accepted from or exposed to browser/mobile clients.
    // Provider-neutral, authenticated live quote route. Axum validates the
    // mapped account, fetches its fresh quote and feeds that observation into
    // the shared state-paced engine before reporting the quote as ready.
    drogon::app().registerHandler("/api/v1/brokers/{1}/quote", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& brokerId) {
        const auto accountId = req->getParameter("account_id");
        const auto instrumentId = req->getParameter("instrument_id");
        if (brokerId.empty() || brokerId.size() > 64 || accountId.empty() || accountId.size() > 256
            || instrumentId.empty() || instrumentId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid broker_id, account_id and instrument_id are required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        const auto path = "/internal/live/brokers/" + drogon::utils::urlEncode(brokerId)
            + "/quote?account_id=" + drogon::utils::urlEncode(accountId)
            + "&instrument_id=" + drogon::utils::urlEncode(instrumentId);
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/orders", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/orders", true);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/orders", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/orders", true);
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/orders/{1}/modify", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& brokerOrderId) {
        if (brokerOrderId.empty() || brokerOrderId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid broker order ID"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyPostJson(req, std::move(cb),
            "/internal/orders/" + drogon::utils::urlEncode(brokerOrderId) + "/modify", true);
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/orders/{1}/cancel", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& brokerOrderId) {
        if (brokerOrderId.empty() || brokerOrderId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid broker order ID"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyPostJson(req, std::move(cb),
            "/internal/orders/" + drogon::utils::urlEncode(brokerOrderId) + "/cancel", true);
    }, {drogon::Post});

    drogon::app().registerHandler("/api/v1/orders/{1}/reconcile", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& clientOrderId) {
        if (clientOrderId.empty() || clientOrderId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid client order ID"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/internal/orders/" + drogon::utils::urlEncode(clientOrderId) + "/reconcile", true);
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/positions", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/positions", true);
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/positions/{1}/protection", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& positionId) {
        if (positionId.empty() || positionId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid broker position ID"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyPostJson(req, std::move(cb),
            "/internal/positions/" + drogon::utils::urlEncode(positionId) + "/protection", true);
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/positions/{1}/close", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& positionId) {
        if (positionId.empty() || positionId.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid position ID"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyPostJson(req, std::move(cb),
            "/internal/positions/" + drogon::utils::urlEncode(positionId) + "/close", true);
    }, {drogon::Post});

    drogon::app().registerHandler("/api/v1/order-operations/{1}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& idempotencyKey) {
        if (idempotencyKey.size() < 12 || idempotencyKey.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid order operation key"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb),
            "/internal/order-operations/" + drogon::utils::urlEncode(idempotencyKey), true);
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/position-operations/{1}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& idempotencyKey) {
        if (idempotencyKey.size() < 12 || idempotencyKey.size() > 128) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid position operation key"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb),
            "/internal/position-operations/" + drogon::utils::urlEncode(idempotencyKey), true);
    }, {drogon::Get});

    // Live order submission and reconciliation remain private Axum operations.
    drogon::app().registerHandler("/api/v1/trading/readiness", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto brokers = req->getParameter("brokers");
        const auto path = "/internal/trading/readiness" +
            (brokers.empty() ? std::string{} : "?brokers=" + drogon::utils::urlEncode(brokers));
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/brokers", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/brokers");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/algorithms", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/algorithms");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/instruments", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/instruments");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/stocks/instruments", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/stocks/instruments");
    }, {drogon::Get});
    // Research pricing, authenticated FX quote routing and deterministic 3D mechanics.
    // These endpoints forward the user's session only; the gateway never injects the live execution token.
    drogon::app().registerHandler("/api/v1/derivatives/price", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/derivatives/price");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/forex/route-preview", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto symbol = req->getParameter("symbol");
        if (symbol.empty() || symbol.size() > 16) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "valid forex symbol is required"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/internal/forex/route-preview?symbol=" + drogon::utils::urlEncode(symbol));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/mechanics/3d/simulate", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/mechanics/3d/simulate");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/mechanics/profiles", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/mechanics/profiles");
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/mechanics/adaptive/temporal", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/mechanics/adaptive/temporal");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/mechanics/evaluate", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/mechanics/evaluate");
    }, {drogon::Post});

    // Backend-authoritative historical provider catalogue.
    drogon::app().registerHandler("/api/v1/backtest/providers", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/backtest/providers");
    }, {drogon::Get});

    // Owner-scoped autonomous historical backtest sessions and cancellation.
    drogon::app().registerHandler("/api/v1/backtest/sessions", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) proxyGet(req, std::move(cb), "/internal/backtest/sessions");
        else proxyPostJson(req, std::move(cb), "/internal/backtest/sessions");
    }, {drogon::Get, drogon::Post});
    drogon::app().registerHandler("/api/v1/backtest/sessions/active", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/backtest/sessions/active");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/sessions/cancel", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/backtest/sessions/cancel");
    }, {drogon::Post});
    drogon::app().registerHandler("/api/v1/backtest/sessions/{1}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& sessionId) {
        proxyGet(req, std::move(cb), "/internal/backtest/sessions/" + drogon::utils::urlEncode(sessionId));
    }, {drogon::Get});

    // Autonomous market-wide backtesting is a separate parent/child workflow.
    // Keep every method owner-authenticated by forwarding the caller's bearer token.
    drogon::app().registerHandler("/api/v1/backtest/autonomous", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) proxyGet(req, std::move(cb), "/internal/backtest/autonomous");
        else if (req->method() == drogon::Post) proxyPostJson(req, std::move(cb), "/internal/backtest/autonomous");
    }, {drogon::Get, drogon::Post});
    drogon::app().registerHandler("/api/v1/backtest/autonomous/{1}/children/{2}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& jobId, const std::string& childId) {
        proxyGet(req, std::move(cb), "/internal/backtest/autonomous/" + drogon::utils::urlEncode(jobId)
            + "/children/" + drogon::utils::urlEncode(childId));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/autonomous/{1}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& jobId) {
        const auto path = "/internal/backtest/autonomous/" + drogon::utils::urlEncode(jobId);
        if (req->method() == drogon::Delete) proxyDelete(req, std::move(cb), path);
        else if (req->method() == drogon::Get) proxyGet(req, std::move(cb), path);
    }, {drogon::Get, drogon::Delete});

    // Historical state-paced replay reads only the explicitly selected Mongo dataset.
    drogon::app().registerHandler("/api/v1/backtest/state-paced", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/backtest/state-paced/mongo");
    }, {drogon::Post});

    // One provider-neutral endpoint; Rust validates the provider and dispatches
    // to its registered historical adapter.
    drogon::app().registerHandler("/api/v1/backtest/run", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/backtest/run");
    }, {drogon::Post});

    // Binance COIN-M historical stream replay.
    drogon::app().registerHandler("/api/v1/backtest/binance-coinm-stream", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/backtest/state-paced/binance-coinm-stream");
    }, {drogon::Post});

    drogon::app().registerHandler("/api/v1/backtest/parameter-sweep/{1}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& runId) {
        proxyGet(req, std::move(cb), "/internal/backtest/parameter-sweep/" + drogon::utils::urlEncode(runId));
    }, {drogon::Get});

    drogon::app().registerHandler("/api/v1/backtest/parameter-sweep", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyPostJson(req, std::move(cb), "/internal/backtest/parameter-sweep");
    }, {drogon::Post});


    // Owner-scoped persisted backtest run history and individual run retrieval.
    drogon::app().registerHandler("/api/v1/backtest/runs", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        std::string path = "/internal/backtest/runs";
        const auto symbol = req->getParameter("symbol");
        const auto limit = req->getParameter("limit");
        const auto cursor = req->getParameter("cursor");
        std::string query;
        if (!symbol.empty()) query += "symbol=" + drogon::utils::urlEncode(symbol);
        if (!limit.empty()) query += (query.empty() ? "" : "&") + std::string("limit=") + drogon::utils::urlEncode(limit);
        if (!cursor.empty()) query += (query.empty() ? "" : "&") + std::string("cursor=") + drogon::utils::urlEncode(cursor);
        if (!query.empty()) path += "?" + query;
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/runs/{1}/summary", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& runId) {
        if (runId.empty() || runId.size() > 160) {
            auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "invalid backtest run ID"}});
            error->setStatusCode(drogon::k400BadRequest);
            cb(error);
            return;
        }
        proxyGet(req, std::move(cb), "/internal/backtest/runs/" + drogon::utils::urlEncode(runId) + "/summary");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/runs/{1}/equity", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& runId) {
        std::string path = "/internal/backtest/runs/" + drogon::utils::urlEncode(runId) + "/equity";
        const auto cursor = req->getParameter("cursor"); const auto limit = req->getParameter("limit");
        const auto from = req->getParameter("from_ms"); const auto to = req->getParameter("to_ms");
        std::string query;
        if (!cursor.empty()) query += "cursor=" + drogon::utils::urlEncode(cursor);
        if (!limit.empty()) query += (query.empty()?"":"&") + std::string("limit=") + drogon::utils::urlEncode(limit);
        if (!from.empty()) query += (query.empty()?"":"&") + std::string("from_ms=") + drogon::utils::urlEncode(from);
        if (!to.empty()) query += (query.empty()?"":"&") + std::string("to_ms=") + drogon::utils::urlEncode(to);
        if (!query.empty()) path += "?" + query; proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/runs/{1}/trades", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& runId) {
        std::string path = "/internal/backtest/runs/" + drogon::utils::urlEncode(runId) + "/trades";
        const auto cursor = req->getParameter("cursor"); const auto limit = req->getParameter("limit");
        const auto from = req->getParameter("from_ms"); const auto to = req->getParameter("to_ms");
        std::string query;
        if (!cursor.empty()) query += "cursor=" + drogon::utils::urlEncode(cursor);
        if (!limit.empty()) query += (query.empty()?"":"&") + std::string("limit=") + drogon::utils::urlEncode(limit);
        if (!from.empty()) query += (query.empty()?"":"&") + std::string("from_ms=") + drogon::utils::urlEncode(from);
        if (!to.empty()) query += (query.empty()?"":"&") + std::string("to_ms=") + drogon::utils::urlEncode(to);
        if (!query.empty()) path += "?" + query; proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/runs/{1}/decisions", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& runId) {
        std::string path = "/internal/backtest/runs/" + drogon::utils::urlEncode(runId) + "/decisions";
        const auto cursor = req->getParameter("cursor"); const auto limit = req->getParameter("limit");
        const auto from = req->getParameter("from_ms"); const auto to = req->getParameter("to_ms");
        std::string query;
        if (!cursor.empty()) query += "cursor=" + drogon::utils::urlEncode(cursor);
        if (!limit.empty()) query += (query.empty()?"":"&") + std::string("limit=") + drogon::utils::urlEncode(limit);
        if (!from.empty()) query += (query.empty()?"":"&") + std::string("from_ms=") + drogon::utils::urlEncode(from);
        if (!to.empty()) query += (query.empty()?"":"&") + std::string("to_ms=") + drogon::utils::urlEncode(to);
        if (!query.empty()) path += "?" + query; proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/runs/{1}/decisions/{2}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& runId, const std::string& decisionId) {
        proxyGet(req, std::move(cb), "/internal/backtest/runs/" + drogon::utils::urlEncode(runId) +
            "/decisions/" + drogon::utils::urlEncode(decisionId));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/backtest/runs/{1}", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb, const std::string& runId) {
        std::string path = "/internal/backtest/runs/" + drogon::utils::urlEncode(runId);
        const auto fillLimit = req->getParameter("fill_limit");
        if (!fillLimit.empty()) path += "?fill_limit=" + drogon::utils::urlEncode(fillLimit);
        proxyGet(req, std::move(cb), path);
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/calendar", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        proxyGet(req, std::move(cb), "/internal/calendar");
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/news", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto category = req->getParameter("category");
        proxyGet(req, std::move(cb), "/internal/news" + (category.empty() ? "" : "?category=" + drogon::utils::urlEncode(category)));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/vector", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        const auto symbol = req->getParameter("symbol");
        proxyGet(req, std::move(cb), "/internal/vector" + (symbol.empty() ? "" : "?symbol=" + drogon::utils::urlEncode(symbol)));
    }, {drogon::Get});
    drogon::app().registerHandler("/api/v1/strategy", [](const drogon::HttpRequestPtr& req,
        std::function<void(const drogon::HttpResponsePtr&)>&& cb) {
        if (req->method() == drogon::Get) {
            proxyGet(req, std::move(cb), "/internal/strategy");
            return;
        }
        auto client = drogon::HttpClient::newHttpClient(upstream());
        auto request = drogon::HttpRequest::newHttpRequest();
        request->setMethod(drogon::Put);
        request->setPath("/internal/strategy");
        request->setContentTypeCode(drogon::CT_APPLICATION_JSON);
        request->setBody(std::string(req->getBody()));
        client->sendRequest(request, [cb = std::move(cb)](drogon::ReqResult result, const drogon::HttpResponsePtr& response) mutable {
            if (result != drogon::ReqResult::Ok || !response) {
                auto error = drogon::HttpResponse::newHttpJsonResponse(Json::Value{{"error", "flow engine unavailable"}});
                error->setStatusCode(drogon::k503ServiceUnavailable);
                cb(error);
                return;
            }
            auto forwarded = drogon::HttpResponse::newHttpResponse();
            forwarded->setStatusCode(response->getStatusCode());
            forwarded->setContentTypeCode(drogon::CT_APPLICATION_JSON);
            forwarded->setBody(std::string(response->getBody()));
            cb(forwarded);
        });
    }, {drogon::Get}); // Strategy mutation is an operator-only operation, not a public API.
    const char* portEnv = std::getenv("QOIN_DROGON_PORT");
    const auto port = portEnv ? std::stoi(portEnv) : 8080;
    const char* hostEnv = std::getenv("QOIN_DROGON_HOST");
    const std::string host = hostEnv ? std::string(hostEnv) : "127.0.0.1";
    drogon::app().addListener(host, static_cast<uint16_t>(port));
    drogon::app().setLogLevel(trantor::Logger::kInfo);
    LOG_INFO << "Qoin gateway listening on " << host << ":" << port << "; upstream=" << upstream();
    drogon::app().run();
}
