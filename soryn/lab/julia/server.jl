# SORYN lab spike server (D1) — Julia gRPC interop probe.
#
# Serves soryn.lab.v1.Lab over gRPC with gRPCServer.jl (HTTP.jl backend) and
# ProtoBuf.jl-generated message types, plus grpc.health.v1. Init is simulated
# with a real delay: health stays NOT_SERVING until the init window elapses,
# then flips to SERVING — the sidecar lifecycle contract soryn-lab's
# wait_healthy gates on.
#
# Usage:
#   julia --project=. server.jl --port 9001 [--init-delay 500]
#
# Codegen: the generated code in gen/ is committed. Regenerate with
#   julia --project=. gen.jl
# after changing soryn.lab.v1.proto.

using gRPCServer
using gRPCServer: StatusCode, GRPCError, HealthStatus

include(joinpath(@__DIR__, "gen", "soryn", "lab", "v1", "v1.jl"))
using .v1

function parse_args(args)
    port = 9001
    init_delay_ms = 0
    debug = false
    i = 1
    while i <= length(args)
        if args[i] == "--port" && i < length(args)
            port = parse(Int, args[i+1]); i += 2
        elseif args[i] == "--init-delay" && i < length(args)
            init_delay_ms = parse(Int, args[i+1]); i += 2
        elseif args[i] == "--debug"
            debug = true; i += 1
        else
            i += 1
        end
    end
    (port = port, init_delay_ms = init_delay_ms, debug = debug)
end

function main()
    (port, init_delay_ms, debug) = parse_args(ARGS)
    server = GRPCServer("127.0.0.1", port; enable_health_check = true, debug_mode = debug)

    # Monotonic per-process call count, assigned by the serving side —
    # lets clients observe that distinct calls reached the sidecar.
    sequence = Threads.Atomic{UInt64}(0)

    register_Lab_Echo!(server) do ctx, request::EchoRequest
        if !isempty(request.fail_with)
            # StatusCode is a module whose @enum instances are bound as module
            # fields (StatusCode.INVALID_ARGUMENT); resolve the wire-name to the
            # enum value, UNKNOWN fallback.
            code = try
                getfield(StatusCode, Symbol(request.fail_with))
            catch
                StatusCode.UNKNOWN
            end
            throw(GRPCError(code, "spike: forced failure ($(request.fail_with))"))
        end
        n = Threads.atomic_add!(sequence, UInt64(1)) + 1
        EchoResponse(payload = request.payload, sequence = n)
    end

    # Simulated init: health stays NOT_SERVING until the window elapses,
    # then SERVING. run() blocks; the init runs on a background task.
    # Both entries are set: the empty name is the overall server health and
    # the service name is what a client probing soryn.lab.v1.Lab receives
    # (gRPCServer.jl defaults unknown services to SERVICE_UNKNOWN).
    @async begin
        if init_delay_ms > 0
            sleep(init_delay_ms / 1000)
        end
        set_health!(server, HealthStatus.SERVING)
        set_health!(server, "soryn.lab.v1.Lab", HealthStatus.SERVING)
        @info "spike: init complete, health SERVING"
        flush(stdout)
        flush(stderr)
    end

    @info "spike: soryn.lab.v1 Lab server listening" port init_delay_ms
    run(server)
end

main()
