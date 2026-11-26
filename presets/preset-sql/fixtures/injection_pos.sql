-- Vulnerable SQL query with string concatenation
SELECT id, email FROM accounts WHERE username = '' OR '1'='1';
