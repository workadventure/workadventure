import { deepmergeIntoCustom, type DeepMergeLeafURI } from "deepmerge-ts";

// A masked repeated field contains the complete new list, including an empty list.
export const mergeSpaceUser = deepmergeIntoCustom<unknown, { DeepMergeArraysURI: DeepMergeLeafURI }>({
    mergeArrays: false,
});
