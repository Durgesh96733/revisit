-- Phase 6: merging duplicate customers. The merged-away record keeps its
-- bills (immutable tax records) and points to the customer it was merged
-- into; its old mobile number still finds that customer.

ALTER TABLE customers ADD COLUMN merged_into INTEGER REFERENCES customers (id);
ALTER TABLE customers ADD COLUMN merged_phone TEXT
    CHECK (merged_phone IS NULL OR merged_phone GLOB '+91[6-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]');
CREATE INDEX customers_merged_phone ON customers (merged_phone) WHERE merged_phone IS NOT NULL;
CREATE INDEX customers_merged_into ON customers (merged_into) WHERE merged_into IS NOT NULL;
