import { RoomApiService } from "./ts-proto-generated/room-api";
import { RoomManagerService } from "./ts-proto-generated/services";

// Node streams reserve null for EOF. Keep protobuf Value encoded across both
// streams so JSON null and a zero-byte deletion remain ordinary messages.
function keepBytes(bytes: Buffer): Buffer {
  return bytes;
}

export const encodeVariableUpdate =
  RoomManagerService.listenVariable.responseSerialize;

export const roomManagerService = {
  ...RoomManagerService,
  listenVariable: {
    ...RoomManagerService.listenVariable,
    responseSerialize: keepBytes,
    responseDeserialize: keepBytes,
  },
};

export const roomApiService = {
  ...RoomApiService,
  listenVariable: {
    ...RoomApiService.listenVariable,
    responseSerialize: keepBytes,
  },
};
