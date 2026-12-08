# Index service operations

1. Use `fronde services ls` to find the service name and the host and port of its API.
2. Save the published OpenAPI 3 document or the result of a GraphQL schema introspection
   query as a JSON file. Convert OpenAPI YAML to JSON before you import it. The file can
   have up to 1 MiB.
3. Import the file. For OpenAPI, use `--path` to set the base path if the API paths are
   relative to it. For GraphQL, use `--path` if the endpoint differs from `/graphql`.

   ```sh
   fronde services schema inventory api.example.org schema.json --path /api
   ```

4. Search for the action you need. Copy its operation name to `fronde describe`.

   ```sh
   fronde search 'read an inventory item'
   fronde describe 'services/inventory/api.example.org/GET/api/items/{id}'
   ```

5. Append the gateway path to `$FRONDE_SERVICES`. Send the displayed method and
   `Authorization: Bearer $FRONDE_HUB_TOKEN`. For OpenAPI, consult the
   original document for schema references. For GraphQL, use the field and its arguments
   to build a query or mutation. Use `GET` for queries when the service supports it.
   A service that requires `POST` for queries applies the same write policy as for mutations.

Import the new file when the published schema changes. The import replaces the catalogue
for one origin. GraphQL discovery covers queries and mutations.
